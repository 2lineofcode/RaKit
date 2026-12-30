use super::*;

impl GitPanel {
    /// Write the result, and stage it when `resolve` is set.
    pub(super) fn write_result(&mut self, resolve: bool, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let Some(editor) = &resolver.editors[RESULT] else {
            return;
        };
        if resolver.stale || self.busy {
            return;
        }
        let text = editor.read(cx).value().to_string();
        let (key, mut conflict) = (resolver.key.clone(), (*resolver.conflict).clone());
        self.write_then(
            cx,
            move |_, stop| {
                let saved = conflict::save(&mut conflict, &text, stop);
                let done = saved.and_then(|()| {
                    if resolve {
                        conflict::stage(&conflict, stop)
                    } else {
                        Ok(())
                    }
                });
                // Whatever reached the disk is in `conflict`, even after a failure.
                Ok((conflict, Some(text), done))
            },
            move |panel, (conflict, text, done), _| {
                panel.written(key, conflict, resolve, text, done)
            },
        );
    }

    /// Forget a resolved file; else keep the draft and the file on show.
    fn written(
        &mut self,
        key: (String, String),
        conflict: Conflict,
        resolving: bool,
        text: Option<String>,
        done: Result<(), String>,
    ) {
        let Some(at) = self.resolvers.iter().position(|r| r.key == key) else {
            return;
        };
        if resolving && done.is_ok() {
            self.resolvers.remove(at);
            self.notice = Some(tf(
                "Marked {0} as resolved. Nothing was committed or continued.",
                &[&key.1],
            ));
            return;
        }
        let resolver = &mut self.resolvers[at];
        // A save can succeed even when staging fails afterwards.
        let wrote = done.is_ok() || conflict.working != resolver.conflict.working;
        if wrote && let Some(text) = text {
            resolver.saved = text;
        }
        resolver.failure = done.err();
        resolver.conflict = Arc::new(conflict);
        resolver.stale = false;
        // The refresh that follows a write reads it again.
        self.opened = Some(crate::git::Opened {
            source: Source::Change {
                path: key.1,
                group: "conflicts".into(),
            },
            files: Vec::new(),
        });
    }

    pub(super) fn ask_resolve(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let Some(editor) = &resolver.editors[RESULT] else {
            return;
        };
        if resolver.stale || self.busy || resolver.document.unresolved() > 0 {
            return;
        }
        let mut detail = tf(
            "Save the result and stage {0}? Nothing is committed or continued.",
            &[&resolver.conflict.path],
        );
        if has_markers(&editor.read(cx).value()) {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The result still has lines that look like conflict markers.",
            ));
        }
        self.confirm(t("Mark as Resolved"), &detail, window, cx, |panel, cx| {
            panel.write_result(true, cx)
        });
    }

    pub(super) fn ask_take(&mut self, pick: Pick, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        if resolver.stale || self.busy {
            return;
        }
        let path = &resolver.conflict.path;
        let mut detail = match pick {
            Pick::Current => tf(
                "Replace {0} with the Current version and stage it?",
                &[path],
            ),
            Pick::Incoming => tf(
                "Replace {0} with the Incoming version and stage it?",
                &[path],
            ),
            Pick::Working => tf("Stage {0} as it is on disk?", &[path]),
            Pick::Delete => tf("Delete {0} and stage the deletion?", &[path]),
        };
        if pick == Pick::Working
            && resolver
                .conflict
                .working
                .as_deref()
                .is_some_and(has_markers)
        {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The file still has lines that look like conflict markers.",
            ));
        }
        if pick != Pick::Working && resolver.conflict.working_is_unique() {
            detail.push_str("\n\n");
            detail.push_str(t(
                "The file on disk differs from both versions. Its content will be lost.",
            ));
        }
        self.confirm(t("Resolve file?"), &detail, window, cx, move |panel, cx| {
            panel.take(pick, cx)
        });
    }

    fn take(&mut self, pick: Pick, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let (key, mut conflict) = (resolver.key.clone(), (*resolver.conflict).clone());
        self.write_then(
            cx,
            move |_, stop| {
                let done = conflict::take(&mut conflict, pick, stop);
                Ok((conflict, done))
            },
            move |panel, (conflict, done), _| panel.written(key, conflict, true, None, done),
        );
    }

    /// Read the file again, dropping the draft after asking.
    pub(super) fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(resolver) = self.resolver() else {
            return;
        };
        let (key, dirty) = (resolver.key.clone(), resolver.dirty());
        let again = move |panel: &mut Self, cx: &mut Context<Self>| {
            panel.resolvers.retain(|resolver| resolver.key != key);
            panel.open_conflict(key.1.clone(), cx);
        };
        if dirty {
            self.confirm(
                t("Discard unsaved edits?"),
                t("The result is read again from the file and the index."),
                window,
                cx,
                again,
            );
        } else {
            again(self, cx);
        }
    }
}
