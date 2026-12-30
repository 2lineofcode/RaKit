use super::*;

impl SftpView {
    /// Open the home folder (`None`) or a folder the user picked in the left panel.
    pub(super) fn open_local(&mut self, pick: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.connecting || self.panel_busy(LEFT) {
            return;
        }
        self.connecting = true;
        self.error = None;
        if self.modal.take().is_some() {
            self.opener = Some(self.panels[LEFT].identity.clone());
        }
        let panel = &mut self.panels[LEFT];
        panel.loading = true;
        panel.epoch += 1;
        let epoch = panel.epoch;
        let saved = self.saved_local.clone();
        let picked = pick.then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: false,
                directories: true,
                multiple: false,
                prompt: Some(t("Select local folder").into()),
            })
        });
        cx.spawn(async move |view, cx| {
            let folder = match picked {
                Some(picked) => match picked.await {
                    Ok(Ok(Some(mut paths))) => paths.pop(),
                    _ => None,
                },
                None => std::env::var_os("HOME").map(PathBuf::from),
            };
            let result = match folder {
                Some(folder) => Some(
                    cx.background_spawn(async move {
                        if pick {
                            service.open_local(&folder)
                        } else {
                            saved
                                .as_deref()
                                .and_then(|path| service.open_local(path).ok())
                                .map_or_else(|| service.local_home(&folder), Ok)
                        }
                    })
                    .await,
                ),
                None => None,
            };
            let _ = view.update(cx, |view, cx| {
                view.connecting = false;
                if view.panels[LEFT].epoch == epoch {
                    view.panels[LEFT].loading = false;
                    match result {
                        Some(Ok(directory)) => {
                            view.left_remote = false;
                            view.set_directory(LEFT, Some(directory), cx);
                        }
                        Some(Err(error)) => view.error = Some(error),
                        None => {}
                    }
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn connect(&mut self, index: usize, host: i64, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.connecting || self.panel_busy(index) {
            return;
        }
        self.connecting = true;
        self.error = None;
        if self.modal.take().is_some() {
            self.opener = Some(self.panels[index].identity.clone());
        }
        let panel = &mut self.panels[index];
        panel.loading = true;
        panel.epoch += 1;
        let epoch = panel.epoch;
        if index == LEFT {
            self.left_remote = true;
        }
        self.set_directory(index, None, cx);
        let side = Self::side(index, true);
        let cancel = Arc::new(AtomicBool::new(false));
        self.connect_cancel = Some((index, cancel.clone()));
        let task = cx.background_spawn(async move { service.connect(side, host, cancel) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.connecting = false;
                view.connect_cancel = None;
                if view.panels[index].epoch == epoch {
                    view.panels[index].loading = false;
                    match result {
                        Ok(directory) => view.set_directory(index, Some(directory), cx),
                        Err(error) => view.error = Some(error),
                    }
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn disconnect(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let panel = &mut self.panels[index];
        if panel.disconnecting {
            return;
        }
        panel.disconnecting = true;
        panel.epoch += 1;
        panel.loading = false;
        if let Some((connecting, cancel)) = &self.connect_cancel
            && *connecting == index
        {
            cancel.store(true, Ordering::Release);
        }
        self.set_directory(index, None, cx);
        let side = Self::side(index, true);
        let task = cx.background_spawn(async move { service.disconnect(side) });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                view.panels[index].disconnecting = false;
                if let Err(error) = result {
                    view.error = Some(error);
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn choose_host(
        &mut self,
        panel: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t("Find a host…")));
        let events = cx.subscribe(&search, |_, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        self.show_modal(
            Modal::Hosts {
                panel,
                search,
                _events: events,
            },
            window,
            cx,
        );
    }
}
