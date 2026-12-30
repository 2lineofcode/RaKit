use super::*;

impl FilePreview {
    /// Take in changes made to the file elsewhere, unless there are edits to keep.
    pub(super) fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(open) = &self.open else {
            return;
        };
        if !self.active
            || self.saving.contains(&open.source.key(&open.path))
            || self.refresh_pending
            || open.image
            || matches!(&open.source, Source::Remote(target) if !target.idle())
        {
            return;
        }
        let source = open.source.clone();
        let original = open.original.clone();
        self.refresh_pending = true;
        let path = open.path.clone();
        let request = self.request;
        let target = path.clone();
        let job =
            cx.background_spawn(async move { source.preview(&target, &AtomicBool::new(false)) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.refresh_pending = false;
                let Ok(read) = read else { return };
                let dirty = this.dirty(cx);
                if this.request != request {
                    return;
                }
                let Some(open) = this.open.as_mut().filter(|open| open.path == path) else {
                    return;
                };
                if open.original != original || this.saving.contains(&open.source.key(&path)) {
                    return;
                }
                if read.text == open.original && open.editable != read.truncated {
                    return;
                }
                if dirty {
                    this.error = Some(CHANGED.to_owned());
                } else {
                    open.original = read.text.clone();
                    open.editable = !read.truncated;
                    if let Some(editor) = &this.editor {
                        editor.update(cx, |editor, cx| editor.set_value(read.text, window, cx));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), Some(text)) = (&self.open, self.text(cx)) else {
            return;
        };
        let source = open.source.clone();
        let key = source.key(&open.path);
        if !open.editable || text == open.original || !self.saving.insert(key.clone()) {
            return;
        }
        let (path, expected) = (open.path.clone(), open.original.clone());
        self.error = None;
        let saved = text.clone();
        let target = path.clone();
        let request = self.request;
        let base = expected.clone();
        let job = cx.background_spawn(async move {
            match source {
                Source::Local(root) => explorer::save(&root, &target, &base, &text),
                Source::Remote(remote) => {
                    remote.save_file(&target, &base, &text, &AtomicBool::new(false))
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.saving.remove(&key);
                let reopened = this.open.as_ref().is_some_and(|open| {
                    open.editable && open.source.key(&open.path) == key && open.original == expected
                });
                if this.request != request && !reopened {
                    if result.is_ok() {
                        Self::acknowledge_draft_save(&mut this.drafts, &key, &expected, saved);
                        cx.emit(Event::Saved);
                    } else if let Err(error) = result
                        && let Some(tab) = this.tabs.iter_mut().find(|tab| tab.key == key)
                    {
                        tab.save_error = Some(error);
                    }
                    cx.notify();
                    return;
                }
                match result {
                    Ok(()) => {
                        if let Some(open) = this.open.as_mut().filter(|open| open.path == path) {
                            open.original = saved;
                        }
                        cx.emit(Event::Saved);
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn acknowledge_draft_save(
        drafts: &mut HashMap<String, (String, String)>,
        path: &str,
        expected: &str,
        saved: String,
    ) {
        if let Some((base, text)) = drafts.get_mut(path)
            && *base == expected
        {
            if *text == saved {
                drafts.remove(path);
            } else {
                *base = saved;
            }
        }
    }
}
