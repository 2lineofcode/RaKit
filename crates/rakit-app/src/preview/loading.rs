use super::*;

impl FilePreview {
    pub fn open(
        &mut self,
        root: String,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restoring = false;
        cx.notify();
        if self.open.as_ref().is_some_and(|open| {
            matches!(&open.source, Source::Local(current) if current == &root)
                && open.path == path
                && (self.editor.is_some() || self.error.is_none())
        }) {
            return self.focus_body(window, cx);
        }
        self.begin_tab(Source::Local(root.clone()), path.clone(), cx);
        if self.resume_saving_tab(window, cx) {
            return;
        }
        let request = self.request;
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if image_format(extension).is_some() {
            self.open.as_mut().unwrap().image = true;
            self.focus_body(window, cx);
            cx.notify();
            return;
        }
        let (base, target) = (root.clone(), path.clone());
        let job = cx.background_spawn(async move { explorer::preview(&base, &target) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.request != request {
                    return;
                }
                match read {
                    Ok(read) => this.show(Source::Local(root), path, read, window, cx),
                    Err(error) => {
                        this.error = Some(error);
                        this.restoring = false;
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn clear_scope(&mut self, cx: &mut Context<Self>) {
        self.stash(cx);
        self.tabs.clear();
        self.discard(cx);
    }

    pub fn set_local_context(&mut self, cx: &mut Context<Self>) {
        if self
            .open
            .as_ref()
            .is_some_and(|open| matches!(open.source, Source::Remote(_)))
        {
            self.clear_scope(cx);
        }
    }

    pub fn matches_remote(&self, target: &RemoteTarget) -> bool {
        // A `cd` keeps the file open: it is still read from its own folder.
        self.open.as_ref().is_some_and(|open| {
            matches!(&open.source, Source::Remote(previous) if previous.same_connection(target))
        })
    }

    pub fn update_remote(
        &mut self,
        target: RemoteTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for tab in &mut self.tabs {
            if let Source::Remote(previous) = &mut tab.source
                && previous.same_connection(&target)
            {
                *previous = target.clone().rooted_at(previous);
            }
        }
        let Some(open) = &mut self.open else { return };
        let target = match &open.source {
            Source::Remote(previous) if previous.same_connection(&target) => {
                target.rooted_at(previous)
            }
            _ => return,
        };
        if self.remote_read.is_some()
            && matches!(&open.source, Source::Remote(previous) if previous != &target)
        {
            let path = open.path.clone();
            self.cancel_remote_read();
            self.open = None;
            self.open_remote(target, path, window, cx);
        } else {
            open.source = Source::Remote(target);
        }
    }

    pub fn open_remote(
        &mut self,
        remote: RemoteTarget,
        path: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.restoring = false;
        cx.notify();
        if self.open.as_ref().is_some_and(|open| {
            open.path == path
                && matches!(&open.source, Source::Remote(target) if target == &remote)
                && (self.editor.is_some() || self.remote_read.is_some() || open.picture.is_some())
        }) {
            return self.focus_body(window, cx);
        }
        self.begin_tab(Source::Remote(remote.clone()), path.clone(), cx);
        if self.resume_saving_tab(window, cx) {
            return;
        }
        let request = self.request;
        let stop = Arc::new(AtomicBool::new(false));
        self.remote_read = Some(stop.clone());
        let name = file_name(&path);
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        if let Some(format) = image_format(extension) {
            self.read_picture(remote, path, format, request, stop, window, cx);
            return;
        }
        let source = Source::Remote(remote.clone());
        let target = path.clone();
        let read_source = source.clone();
        let job = cx.background_spawn(async move { read_source.preview(&target, &stop) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.request != request {
                    return;
                }
                this.remote_read = None;
                if !remote.is_current() {
                    this.clear_scope(cx);
                    return;
                }
                match read {
                    Ok(read) => this.show(source, path, read, window, cx),
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
        self.focus_body(window, cx);
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn read_picture(
        &mut self,
        remote: RemoteTarget,
        path: String,
        format: ImageFormat,
        request: u64,
        stop: Arc<AtomicBool>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(open) = &mut self.open {
            open.image = true;
        }
        self.actual_size = false;
        let target = remote.clone();
        let job = cx.background_spawn(async move { target.image(&path, &stop) });
        cx.spawn_in(window, async move |this, cx| {
            let read = job.await;
            let _ = this.update(cx, |this, cx| {
                if this.request != request {
                    return;
                }
                this.remote_read = None;
                if !remote.is_current() {
                    this.clear_scope(cx);
                    return;
                }
                match (read, &mut this.open) {
                    (Ok(bytes), Some(open)) => {
                        open.picture = Some(Arc::new(Image::from_bytes(format, bytes)));
                    }
                    (Err(error), Some(open)) => {
                        open.image = false;
                        this.error = Some(error);
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        self.focus_body(window, cx);
        cx.notify();
    }

    /// Let GPUI forget a picture that is no longer shown.
    pub(super) fn release_picture(&mut self, cx: &mut App) {
        if let Some(picture) = self.open.as_mut().and_then(|open| open.picture.take()) {
            picture.remove_asset(cx);
        }
    }

    pub(super) fn cancel_remote_read(&mut self) {
        if let Some(stop) = self.remote_read.take() {
            stop.store(true, Ordering::Release);
        }
    }

    pub(super) fn show(
        &mut self,
        source: Source,
        path: String,
        read: explorer::Preview,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let name = file_name(&path);
        let language = language(&name);
        let draft = self.drafts.remove(&source.key(&path));
        self.error = draft
            .as_ref()
            .filter(|(base, _)| *base != read.text)
            .map(|_| CHANGED.to_owned())
            .or_else(|| {
                read.truncated
                    .then(|| "Showing partial file contents.".into())
            });
        let (original, text) = draft.unwrap_or_else(|| (read.text.clone(), read.text));
        let key = source.key(&path);
        let mut tab = self.tabs.iter_mut().find(|tab| tab.key == key);
        let save_error = tab.as_mut().and_then(|tab| tab.save_error.take());
        self.error = self.error.take().or(save_error);
        if !self.restoring {
            self.rendered = tab.as_ref().is_none_or(|tab| tab.rendered);
        }
        self.editor = tab
            .and_then(|tab| tab.editor.take())
            .filter(|editor| editor.read(cx).value() == text);
        if self.editor.is_none() {
            self.show_editor(&path, text, window, cx);
        }
        self.editor_watch = self
            .editor
            .as_ref()
            .map(|editor| cx.observe(editor, |_, _, cx| cx.notify()));
        let watch = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this
                    .update_in(cx, |this, window, cx| this.refresh(window, cx))
                    .is_err()
                {
                    return;
                }
            }
        });
        self.open = Some(Open {
            source,
            path,
            original,
            editable: !read.truncated,
            image: false,
            picture: None,
            markdown: language == "markdown",
            _watch: watch,
        });
        if !std::mem::take(&mut self.restoring) {
            self.focus_body(window, cx);
        }
        cx.notify();
    }

    pub(super) fn show_editor(
        &mut self,
        path: &str,
        text: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language(language(&file_name(path)))
                .line_number(true)
                .folding(true)
                .searchable(true)
                .soft_wrap(false)
        });
        editor.update(cx, |editor, cx| editor.set_value(text, window, cx));
        self.editor = Some(editor);
    }
}
