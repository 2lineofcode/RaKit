use super::*;

impl Explorer {
    pub(super) fn open_found_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entry = self.found.as_ref().and_then(|found| {
            let mut files = found
                .entries
                .iter()
                .filter(|entry| !entry.is_dir && !entry.symlink);
            files
                .clone()
                .find(|entry| {
                    self.selected
                        .as_ref()
                        .is_some_and(|selected| selected.path == entry.path)
                })
                .or_else(|| files.next())
                .cloned()
        });
        if let Some(entry) = entry {
            self.select(entry.clone(), cx);
            self.open_file(entry.path, window, cx);
        }
    }

    pub(super) fn set_finding(
        &mut self,
        finding: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.root.is_none() {
            return;
        }
        self.finding = finding;
        self.found = None;
        self.error = None;
        if let Some((stop, _)) = self.seeking.take() {
            stop.store(true, Ordering::Release);
        }
        self.find
            .update(cx, |find, cx| find.set_value("", window, cx));
        if finding {
            self.find.focus_handle(cx).focus(window, cx);
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn find_files(&mut self, cx: &mut Context<Self>) {
        if let Some((stop, _)) = self.seeking.take() {
            stop.store(true, Ordering::Release);
        }
        self.found = None;
        cx.notify();
        let query = self.find.read(cx).value().trim().to_owned();
        let Some(root) = self
            .root
            .clone()
            .filter(|_| self.finding && !query.is_empty())
        else {
            return;
        };
        let remote = self.remote.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let cancelled = stop.clone();
        let scope = self.scope.clone();
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
            if cancelled.load(Ordering::Acquire) {
                return;
            }
            let flag = cancelled.clone();
            let found = cx
                .background_spawn(async move {
                    match remote {
                        Some(remote) => remote.search_files(&query, false, &flag),
                        None => explorer::search(&root, &query, false, &flag),
                    }
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if scope.load(Ordering::Acquire) || cancelled.load(Ordering::Acquire) {
                    return;
                }
                match found {
                    Ok(found) => {
                        this.found = Some(found);
                        this.error = None;
                    }
                    Err(error) => this.error = Some(error),
                }
                cx.notify();
            });
        });
        self.seeking = Some((stop, task));
    }

    pub fn show_search(&mut self, searching: bool, window: &mut Window, cx: &mut Context<Self>) {
        if searching && self.root.is_none() {
            return;
        }
        self.timeline = false;
        self.searching = searching;
        if searching {
            self.query.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if query.trim().is_empty() {
            return;
        }
        let (case, regex, hidden) = (self.case_sensitive, self.regex, self.hidden);
        self.matches = None;
        self.run(
            window,
            cx,
            move |root, remote, stop| match remote {
                Some(remote) => remote.content_search(&query, case, regex, hidden, stop),
                None => explorer::content_search(root, &query, case, regex, hidden, stop),
            },
            |this, matches, _, _| this.matches = Some(matches),
        );
    }
}
