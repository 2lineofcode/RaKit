use super::*;

impl DatabaseView {
    pub(in crate::database) fn forget_postgres_query_cache(&mut self, profile: i64) {
        for tab in &mut self.tabs {
            if let Content::Query(query) = &mut tab.content {
                query.connections.remove(&(profile, None));
            }
        }
    }

    pub(in crate::database) fn switch_query_connection(
        &mut self,
        id: u64,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let Content::Query(query) = &tab.content else {
            return;
        };
        if (tab.profile == profile && !query.detached)
            || query.running.is_some()
            || query.file.as_ref().is_some_and(|file| file.target_pending)
        {
            return;
        }
        if !self.supports_query_files(profile)
            && (query.file.is_some() || !self.postgres_query_available(profile))
        {
            return;
        }
        if tab.profile == profile {
            if let Some(query) = self.query_mut(id) {
                query.detached = false;
                query.last_shortcut.set(None);
                cx.notify();
            }
            return;
        }
        if self.save_file_target(id, profile, window, cx) {
            return;
        }
        self.apply_query_connection(id, profile, window, cx);
    }

    pub(in crate::database) fn apply_query_connection(
        &mut self,
        id: u64,
        profile: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(previous) = self
            .tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.profile)
        else {
            return;
        };
        let previous = (previous, self.path(previous));
        let path = self.path(profile);
        let Some(Tab {
            profile: target,
            content: Content::Query(query),
            error,
            ..
        }) = self.tab(id)
        else {
            return;
        };
        let restored = query
            .connections
            .remove(&(profile, path))
            .unwrap_or_else(|| ConnectionQuery {
                draft: None,
                rows: None,
                projected: None,
                ran: String::new(),
                note: None,
                error: None,
                grid: result::Grid::new(window, cx),
            });
        let state = ConnectionQuery {
            draft: query.file.is_none().then(|| query.editor.read(cx).value()),
            rows: std::mem::replace(&mut query.rows, restored.rows),
            projected: std::mem::replace(&mut query.projected, restored.projected),
            ran: std::mem::replace(&mut query.ran, restored.ran),
            note: std::mem::replace(&mut query.note, restored.note),
            error: std::mem::replace(error, restored.error),
            grid: std::mem::replace(&mut query.grid, restored.grid),
        };
        query.connections.insert(previous, state);
        *target = profile;
        query.detached = false;
        query.completion.profile.set(profile);
        query.last_shortcut.set(None);
        query.completion.templates.clear();
        query.editor.update(cx, |editor, cx| {
            if query.file.is_none() {
                editor.set_value(restored.draft.unwrap_or_default(), window, cx);
            } else {
                editor.dismiss_lsp_overlays(cx);
            }
        });
        cx.notify();
    }
}
