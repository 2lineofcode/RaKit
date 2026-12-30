use super::*;

impl Vault {
    pub(super) fn visible(&self, cx: &App) -> impl Iterator<Item = &Host> {
        let query = self.search.read(cx).value().trim().to_lowercase();
        self.hosts.iter().filter(move |host| {
            if query.is_empty() {
                return true;
            }
            let port = host.port.map(|port| port.to_string()).unwrap_or_default();
            format!("{} {} {} {port}", host.label, host.address, host.username)
                .to_lowercase()
                .contains(&query)
        })
    }

    pub(super) fn current_host(&self, cx: &App) -> Option<i64> {
        self.visible(cx)
            .find(|host| Some(host.id) == self.current)
            .or_else(|| self.visible(cx).next())
            .map(|host| host.id)
    }

    pub(super) fn focus_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.visible(cx).nth(index).map(|host| host.id) else {
            return;
        };
        self.current = Some(id);
        if let Some(handles) = self.handles.get(&id) {
            handles[CONNECT].focus(window, cx);
        }
        self.scroll.scroll_to_item(
            index / usize::from(crate::ui::card_grid_columns(window)),
            ScrollStrategy::Center,
        );
        cx.notify();
    }

    /// Keys on a focused host control: move between hosts, or reorder on the handle.
    pub(super) fn host_grid_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows: Vec<i64> = self.visible(cx).map(|host| host.id).collect();
        let focused = rows.iter().enumerate().find_map(|(index, id)| {
            let handles = self.handles.get(id)?;
            let control = handles
                .iter()
                .position(|handle| handle.is_focused(window))?;
            Some((index, control))
        });
        let Some((index, control)) = focused else {
            return;
        };
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        if modifiers.alt && control == GRIP && matches!(key, "up" | "down") {
            cx.stop_propagation();
            let other = if key == "up" {
                index.checked_sub(1)
            } else {
                Some(index + 1)
            };
            if let Some(&target) = other.and_then(|other| rows.get(other))
                && !event.is_held
            {
                self.place_host(rows[index], target, window, cx);
            }
            return;
        }
        if modifiers.modified() {
            return;
        }
        let columns = usize::from(crate::ui::card_grid_columns(window));
        let row = index / columns;
        let next = match key {
            "up" if row > 0 => index - columns,
            "down" if row < (rows.len() - 1) / columns => (index + columns).min(rows.len() - 1),
            "left" if index % columns > 0 => index - 1,
            "right" if index % columns + 1 < columns && index + 1 < rows.len() => index + 1,
            "up" | "down" | "left" | "right" => index,
            "home" => 0,
            "end" => rows.len() - 1,
            _ => return,
        };
        cx.stop_propagation();
        self.focus_row(next, window, cx);
    }

    pub(in crate::workspace) fn set_visible(
        &mut self,
        visible: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !visible {
            cx.stop_active_drag(window);
        }
        if !visible && self.tab == Tab::Sftp && self.sftp.read(cx).dialog_open() {
            self.last_focus = None;
        }
        self.sftp.update(cx, |view, cx| {
            view.set_visible(visible && self.tab == Tab::Sftp, window, cx);
        });
        self.tunnels.update(cx, |view, cx| {
            view.set_visible(visible && self.tab == Tab::Tunnels, window, cx);
        });
        cx.notify();
    }

    pub(super) fn select_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        self.tab = TABS[index].0;
        self.set_visible(true, window, cx);
        self.tab_focus[index].focus(window, cx);
        cx.notify();
    }

    /// The search box exists only once a host is saved. Focusing it while it is
    /// hidden would leave shortcuts such as ⌥3 with nowhere to go.
    pub(super) fn focus_home(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.hosts.is_empty() {
            self.search.focus_handle(cx).focus(window, cx);
        } else if self.writable && !self.pending {
            self.add_focus.focus(window, cx);
        } else if self.ready {
            self.tab_focus[0].focus(window, cx);
        } else {
            // Still loading: the page keeps the keyboard until the list arrives.
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn close_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_active_drag(window);
        let workspace = self.workspace.clone();
        // Closing the page updates this vault's visibility.
        window.defer(cx, move |window, cx| {
            let _ = workspace.update(cx, |workspace, cx| workspace.close_ssh(window, cx));
        });
    }

    /// Escape: a drag first, then the dialog, then the page.
    pub(super) fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if cx.stop_active_drag(window) {
            return;
        }
        if self.tab == Tab::Tunnels && self.tunnels.update(cx, |view, cx| view.dismiss(window, cx))
        {
            return;
        }
        if self.tab == Tab::Sftp && self.sftp.update(cx, |view, cx| view.dismiss(window, cx)) {
            return;
        }
        if self.tab == Tab::Hosts && (self.editor.is_some() || self.removing.is_some()) {
            self.close_dialog(window, cx);
        } else {
            self.close_page(window, cx);
        }
    }
}
