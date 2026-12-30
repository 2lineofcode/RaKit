use super::*;

impl GitPanel {
    /// Ask for a name or a message before the action.
    pub(super) fn prompt_for(
        &mut self,
        ask: Ask,
        title: &'static str,
        value: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let value = value.to_owned();
        self.answer.update(cx, |input, cx| {
            input.set_value("", window, cx);
            input.insert(value, window, cx);
        });
        self.answer.focus_handle(cx).focus(window, cx);
        self.ask = Some((ask, title));
        cx.notify();
    }

    pub(super) fn answer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if let Some((Ask::Commit(action, selection, mode), _)) = self.ask.clone() {
            if !self.offers_stash() && self.action_ready(action, cx) {
                let text = match action {
                    "squash" | "reword" => self.rewrite_message.read(cx).value().to_string(),
                    "rebase" | "branch" | "tag" => self.answer.read(cx).value().trim().to_owned(),
                    _ => String::new(),
                };
                self.commit_action(action, selection, mode, text, cx);
            }
            return;
        }
        let text = self.answer.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some((ask, _)) = self.ask.take() else {
            return;
        };
        self.focus_after_ask(&ask, window, cx);
        match ask {
            Ask::Commit(..) | Ask::Worktrees(_) => unreachable!(),
            Ask::Worktree => {
                self.prompt_for(
                    Ask::LaunchAgent(text),
                    t("Create worktree and launch CLI agent"),
                    "codex",
                    window,
                    cx,
                );
            }
            Ask::LaunchAgent(name) => {
                if !crate::pane::is_agent_executable(&text) {
                    self.error =
                        Some(t("Enter a supported CLI agent executable without arguments.").into());
                    self.prompt_for(
                        Ask::LaunchAgent(name),
                        t("Create worktree and launch CLI agent"),
                        &text,
                        window,
                        cx,
                    );
                    return;
                }
                self.write_then(
                    cx,
                    move |repo, stop| {
                        let git::Repository::Local(cwd) = repo else {
                            return Err("Select a local repository.".into());
                        };
                        git::branches::agent_worktree(cwd, &name, stop)
                            .map_err(|error| rakit_core::i18n::translate(&error))
                    },
                    move |_, path, cx| cx.emit(Event::Worktree(path, Some(text))),
                );
            }
            Ask::Branch(action, branch) => self.branch_action(action, branch, text, cx),
            Ask::Comment(place) => {
                self.add_comment(place, text);
                cx.notify();
            }
        }
    }

    pub(super) fn action_ready(&self, action: &str, cx: &App) -> bool {
        match action {
            "squash" | "reword" => {
                let message = self.rewrite_message.read(cx).value();
                !message.trim().is_empty() && commit_message_valid(&message)
            }
            "rebase" | "branch" | "tag" => !self.answer.read(cx).value().trim().is_empty(),
            _ => true,
        }
    }

    /// Choose rows of the changes list; `order` is what is on screen.
    pub(super) fn choose(
        &mut self,
        key: (String, String),
        order: &[(String, String)],
        extend: bool,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        let at = |wanted: &(String, String)| order.iter().position(|row| row == wanted);
        let from = self.anchor.as_ref().and_then(at);
        if extend && let (Some(from), Some(to)) = (from, at(&key)) {
            self.marked = order[from.min(to)..=from.max(to)].to_vec();
        } else if toggle {
            match self.marked.iter().position(|row| *row == key) {
                Some(index) => {
                    self.marked.remove(index);
                }
                None => self.marked.push(key.clone()),
            }
            self.anchor = Some(key.clone());
        } else {
            self.marked = vec![key.clone()];
            self.anchor = Some(key.clone());
        }
        // One row has a preview; several have none.
        match self.marked.as_slice() {
            [(path, group)] => self.open_change(path.clone(), group.clone(), cx),
            _ => {
                self.stop.store(true, Ordering::Release);
                self.loading = false;
                self.close_detail();
                cx.notify();
            }
        }
    }

    /// Stage, unstage or stash the chosen rows.
    pub(super) fn update_marked(&mut self, action: &'static str, cx: &mut Context<Self>) {
        let files: Vec<git::DiscardFile> = self
            .marked
            .iter()
            .map(|(path, group)| git::DiscardFile {
                path: path.clone(),
                group: group.clone(),
            })
            .collect();
        self.change_files(action, files, cx);
    }

    pub(super) fn change_files(
        &mut self,
        action: &'static str,
        files: Vec<git::DiscardFile>,
        cx: &mut Context<Self>,
    ) {
        self.write(cx, move |repo, stop| match repo {
            git::Repository::Remote(remote) => remote.change_index(action, &files, "", stop),
            git::Repository::Local(cwd) => match action {
                "stage" => git::staging::change(cwd, &files[0].path, &files[0].group, stop),
                "stage-all" => git::staging::all(cwd, stop),
                "unstage-all" => git::staging::unstage_all(cwd, stop),
                "discard" => git::discard::discard(cwd, &files, stop),
                _ => git::staging::selected(cwd, action, &files, stop),
            },
        });
    }

    pub(super) fn compare(&mut self, newer: String, older: String, cx: &mut Context<Self>) {
        let selection = format!("{newer},{older}");
        let identical = newer == older;
        self.read(
            cx,
            move |repo, stop| {
                if identical {
                    Ok(String::new())
                } else {
                    repo.commit_action("compare", &selection, "", "", "", stop)
                }
            },
            move |panel, diff, _| {
                panel.close_detail();
                panel.lines = diff_lines(&diff);
                panel.comparison = Some((older, newer));
            },
        );
    }

    pub(super) fn prepare_commit_action(
        &mut self,
        action: &'static str,
        hashes: String,
        mode: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.stash_retry = None;
        self.stash_reapply = true;
        self.stash_message
            .update(cx, |input, cx| input.set_value("", window, cx));
        let target = self.target.clone();
        let tab = self.tab;
        let expected = target.clone();
        self.stop.store(true, Ordering::Release);
        self.stop = Arc::default();
        let stop = self.stop.clone();
        let flag = stop.clone();
        self.loading = true;
        self.error = None;
        let job = cx.background_spawn(async move {
            let repo = target
                .repository()
                .ok_or("Waiting for the shell directory.")?;
            let context = git::commit_actions::context(
                &repo.commit_action("context", "", "", "", "", &flag)?,
            )?;
            let selection = format!("{}:{}:{hashes}", context.head, context.reference);
            let message = match action {
                "squash" | "reword" => {
                    let message = repo.commit_action("message", &hashes, "", "", "", &flag)?;
                    if action == "squash" {
                        message.trim_end_matches('\n').to_owned()
                    } else {
                        message
                    }
                }
                _ => String::new(),
            };
            Ok::<_, String>((selection, message))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |panel, window, cx| {
                if stop.load(Ordering::Acquire) || panel.tab != tab || panel.target != expected {
                    return;
                }
                panel.loading = false;
                match result {
                    Ok((selection, message)) => {
                        let ask = Ask::Commit(action, selection, mode);
                        let (title, ..) = view::commit_action_labels(action, mode);
                        match action {
                            "squash" | "reword" => {
                                panel
                                    .rewrite_message
                                    .update(cx, |input, cx| input.set_value(message, window, cx));
                                panel.rewrite_message.focus_handle(cx).focus(window, cx);
                                panel.ask = Some((ask, title));
                            }
                            "rebase" | "branch" | "tag" => {
                                panel.prompt_for(ask, title, "", window, cx);
                            }
                            _ => {
                                panel.action_focus.focus(window, cx);
                                panel.ask = Some((ask, title));
                            }
                        }
                    }
                    Err(error) => panel.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// `text` is a new ref, a rebase destination, or an edited commit message.
    pub(super) fn commit_action(
        &mut self,
        action: &'static str,
        selection: String,
        mode: &'static str,
        text: String,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.stash_retry = (!matches!(action, "reword" | "stash-apply" | "stash-delete"))
            .then(|| (action, selection.clone(), mode, text.clone()));
        self.run_commit_action(action, selection, mode.to_owned(), text, cx);
    }

    pub(super) fn stash_message_valid(&self, cx: &App) -> bool {
        let message = self.stash_message.read(cx).value();
        message.len() <= 128 && !message.chars().any(char::is_control)
    }

    pub(super) fn stash_and_continue(&mut self, cx: &mut Context<Self>) {
        if self.busy || !self.stash_message_valid(cx) {
            return;
        }
        if let Some((action, selection, mode, text)) = self.stash_retry.take() {
            let message = self.stash_message.read(cx).value();
            let stash = if self.stash_reapply { "apply" } else { "keep" };
            let mode = format!("{mode}\u{1f}{stash}\u{1f}{message}");
            self.run_commit_action(action, selection, mode, text, cx);
        }
    }

    fn run_commit_action(
        &mut self,
        action: &'static str,
        selection: String,
        mode: String,
        text: String,
        cx: &mut Context<Self>,
    ) {
        let (name, message) = if matches!(action, "reword" | "squash") {
            (String::new(), text)
        } else {
            (text, String::new())
        };
        self.write(cx, move |repo, stop| {
            // A notice, such as "your changes remain in Stashes", is shown too.
            match repo.commit_action(action, &selection, &name, &mode, &message, stop) {
                Err(error) if action == "reword"
                    && error == "Commit or stash changes before changing revisions." => {
                    Err(t("Restart RaKit or reconnect SSH to load the updated commit-message action. Your draft is preserved.").into())
                }
                Ok(notice) if notice.is_empty() => Ok(()),
                Ok(notice) | Err(notice) => Err(notice),
            }
        });
    }

    pub(super) fn save_patch(&mut self, selection: String, cx: &mut Context<Self>) {
        self.read(
            cx,
            move |repo, stop| repo.commit_action("patch", &selection, "", "", "", stop),
            |_, patch, cx| {
                let home = std::env::var_os("HOME").unwrap_or_default();
                let folder = std::path::PathBuf::from(home).join("Downloads");
                let picked = cx.prompt_for_new_path(&folder, Some("changes.patch"));
                cx.spawn(async move |this, cx| {
                    let Ok(Ok(Some(path))) = picked.await else {
                        return;
                    };
                    let written = cx
                        .background_spawn(async move { std::fs::write(path, patch) })
                        .await;
                    if written.is_err() {
                        let _ = this.update(cx, |panel, cx| {
                            panel.error = Some("Unable to save the patch.".into());
                            cx.notify();
                        });
                    }
                })
                .detach();
            },
        );
    }

    pub(super) fn branch_action(
        &mut self,
        action: &'static str,
        branch: Branch,
        name: String,
        cx: &mut Context<Self>,
    ) {
        let current = match &self.data {
            Some(Loaded::Branches(branches)) => branches.iter().find(|b| b.current).cloned(),
            _ => None,
        };
        let mut request = serde_json::json!({
            "action": action,
            "reference": branch.reference,
            "hash": branch.hash,
            "name": name,
        });
        match action {
            "create" => request["checkout"] = true.into(),
            "merge" => {
                let Some(current) = current else {
                    return;
                };
                request["targetReference"] = current.reference.into();
                request["targetHash"] = current.hash.into();
            }
            _ => {}
        }
        self.tip = None;
        self.tip_history = None;
        self.write(cx, move |repo, stop| match repo {
            git::Repository::Local(cwd) => git::branch_action(cwd, request, stop),
            git::Repository::Remote(remote) => remote.branch_action(request, stop),
        });
    }
}
