use super::*;

impl SftpView {
    pub(super) fn show_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        if self.modal.is_none() {
            self.opener = window.focused(cx);
        }
        self.gesture_revision += 1;
        self.form_error = None;
        self.modal_serial += 1;
        match &modal {
            Modal::Hosts { search, .. } => search.focus_handle(cx).focus(window, cx),
            Modal::Name { input, .. } => {
                let focus = input.focus_handle(cx);
                focus.focus(window, cx);
                window.defer(cx, move |window, cx| {
                    focus.dispatch_action(&SelectAll, window, cx)
                });
            }
            _ => self.dialog_focus.focus(window, cx),
        }
        self.modal = Some(modal);
        cx.notify();
    }

    pub(super) fn dismissed_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(Modal::Transfer { preview, .. }) = self.modal.take()
            && !self.busy
        {
            self.discard(preview.id, cx);
        }
        self.form_error = None;
    }

    /// Close the dialog, dropping a staged transfer.
    pub(super) fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dismissed_preview(cx);
        if let Some(opener) = self.opener.take() {
            opener.focus(window, cx);
        }
        cx.notify();
    }

    pub(super) fn discard(&self, id: String, cx: &mut Context<Self>) {
        if let Some(service) = self.service.clone() {
            cx.background_spawn(async move { service.discard(&id) })
                .detach();
        }
    }

    /// Start a file action on a panel; `destination` overrides the other panel's folder.
    pub(super) fn act(
        &mut self,
        index: usize,
        action: Action,
        names: Vec<String>,
        destination: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(directory) = self.panels[index].directory.clone() else {
            return;
        };
        if self.panel_busy(index) {
            return;
        }
        self.error = None;
        match action {
            Action::Transfer => {
                if self.connected() && self.panels[index].can_transfer(&names) {
                    self.prepare(index, names, destination, window, cx);
                }
            }
            Action::Delete => {
                if !names.is_empty() {
                    self.show_modal(
                        Modal::Delete {
                            panel: index,
                            directory,
                            names,
                        },
                        window,
                        cx,
                    );
                }
            }
            Action::Mkdir | Action::Rename => {
                if action == Action::Rename && names.len() != 1 {
                    return;
                }
                let value = if action == Action::Rename {
                    names[0].clone()
                } else {
                    String::new()
                };
                let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
                let events = cx.subscribe_in(&input, window, |view, _, event, window, cx| {
                    if matches!(
                        event,
                        InputEvent::PressEnter {
                            secondary: false,
                            shift: false
                        }
                    ) {
                        view.submit(window, cx);
                    }
                });
                self.show_modal(
                    Modal::Name {
                        action,
                        panel: index,
                        directory,
                        names,
                        input,
                        _events: events,
                    },
                    window,
                    cx,
                );
            }
        }
    }

    /// Confirm the open dialog.
    pub(super) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        if self.busy {
            return;
        }
        type Write = Box<dyn FnOnce() -> Result<(), String> + Send>;
        let mut written = None;
        let mut staged = None;
        let write: Write = match &self.modal {
            Some(Modal::Transfer { preview, replace }) => {
                if preview.conflicts > 0 && !replace {
                    return;
                }
                let (id, replace) = (preview.id.clone(), *replace);
                staged = Some(id.clone());
                Box::new(move || service.enqueue(&id, replace))
            }
            Some(Modal::Name {
                action,
                panel,
                directory,
                names,
                input,
                ..
            }) => {
                let name = input.read(cx).value().to_string();
                if name.is_empty() {
                    return;
                }
                written = Some((*panel, directory.token.clone()));
                let side = Self::side(*panel, directory.remote);
                let (token, path) = (directory.token.clone(), directory.path.clone());
                if *action == Action::Rename {
                    let old = names[0].clone();
                    Box::new(move || service.rename(side, &token, &path, &old, &name))
                } else {
                    Box::new(move || service.mkdir(side, &token, &path, &name))
                }
            }
            Some(Modal::Delete {
                panel,
                directory,
                names,
            }) => {
                written = Some((*panel, directory.token.clone()));
                let side = Self::side(*panel, directory.remote);
                let (token, path) = (directory.token.clone(), directory.path.clone());
                let names = names.clone();
                Box::new(move || service.delete(side, &token, &path, &names))
            }
            _ => return,
        };
        self.busy = true;
        self.form_error = None;
        let serial = self.modal_serial;
        let task = cx.background_spawn(async move { write() });
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update_in(cx, |view, window, cx| {
                view.busy = false;
                let open = view.modal.is_some() && view.modal_serial == serial;
                match result {
                    Ok(()) => {
                        if open {
                            view.modal = None;
                            if let Some(opener) = view.opener.take() {
                                opener.focus(window, cx);
                            }
                        }
                        if written.is_none() {
                            view.queue_open = true;
                            view.start_poll(cx);
                        }
                    }
                    Err(error) if open => view.form_error = Some(error),
                    Err(error) => {
                        if let Some(id) = staged {
                            view.discard(id, cx);
                        }
                        view.error = Some(error);
                    }
                }
                // Also after a failure: a recursive delete is not a transaction.
                if let Some((index, token)) = written
                    && view.panels[index]
                        .directory
                        .as_ref()
                        .is_some_and(|d| d.token == token)
                {
                    view.refresh(index, cx);
                }
                view.flush_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
