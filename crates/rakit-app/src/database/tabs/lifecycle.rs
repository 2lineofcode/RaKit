use crate::database::*;

impl DatabaseView {
    pub(in crate::database) fn tab(&mut self, id: u64) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.id == id)
    }

    pub(in crate::database) fn can_open_tab(&mut self, cx: &mut Context<Self>) -> bool {
        if self.tabs.len() < TABS {
            return true;
        }
        self.error = Some(TAB_LIMIT);
        cx.notify();
        false
    }

    pub(in crate::database) fn push_tab(
        &mut self,
        profile: i64,
        content: Content,
        cx: &mut Context<Self>,
    ) -> u64 {
        if self.error == Some(TAB_LIMIT) {
            self.error = None;
        }
        self.next_id += 1;
        let id = self.next_id;
        self.tabs.push(Tab {
            id,
            focus: cx.focus_handle(),
            profile,
            content,
            error: None,
            generation: 0,
            load: None,
        });
        self.active = Some(id);
        cx.notify();
        id
    }

    pub(in crate::database) fn open_table(
        &mut self,
        profile: i64,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let open = self.tabs.iter().find(|tab| {
            tab.profile == profile
                && matches!(&tab.content, Content::Table(table) if table.name == name)
        });
        if let Some(tab) = open {
            self.active = Some(tab.id);
            cx.notify();
            return;
        }
        if !self.can_open_tab(cx) {
            return;
        }
        let postgres_relation = match self.catalogs.get(&profile) {
            Some(Catalog::Postgres(catalog)) => catalog
                .relations
                .iter()
                .find(|relation| relation.qualified() == name)
                .cloned()
                .or_else(|| postgres::Relation::from_qualified(&name)),
            _ if self.server_engine(profile).is_some() => postgres::Relation::from_qualified(&name),
            _ => None,
        };
        let engine = self.server_engine(profile);
        let sql = query::table_statement(engine, &name, 100, 0);
        let grid = result::Grid::new(window, cx);
        let table = Table {
            postgres_relation,
            query: query::Query::new(sql, profile, Some(name.clone()), window, cx),
            name,
            page: None,
            page_offset: 0,
            grid,
            structure: None,
            properties: false,
            diagram: None,
            show_diagram: false,
            er_focus: cx.focus_handle(),
            section: Default::default(),
            property_focus: std::array::from_fn(|_| cx.focus_handle()),
            property_scroll: ScrollHandle::new(),
            copied: false,
        };
        let id = self.push_tab(profile, Content::Table(Box::new(table)), cx);
        self.reload(id, cx);
    }

    /// Change what a table tab shows, then read it again.
    pub(in crate::database) fn change_table(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Table),
    ) {
        if let Some(Tab {
            content: Content::Table(table),
            ..
        }) = self.tab(id)
        {
            change(table);
            self.reload(id, cx);
        }
    }

    pub fn close_active(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.active else {
            return false;
        };
        self.request_close_tab(id, cx);
        true
    }

    pub(in crate::database) fn tab_running(&self, id: u64) -> bool {
        self.query(id).is_some_and(|query| query.running.is_some())
    }

    pub(in crate::database) fn can_close_tabs(&self, keep: Option<u64>) -> bool {
        !self.busy
            && !self
                .tabs
                .iter()
                .any(|tab| Some(tab.id) != keep && self.tab_running(tab.id))
    }

    pub(in crate::database) fn request_close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self.busy && !self.tab_running(id) {
            self.close_tab(id, cx);
        }
    }

    pub(in crate::database) fn close_tab(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.save_query_file(id, true, cx) {
            return;
        }
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        if matches!(&self.dialog, Some(dialog::Dialog::SqlAi(dialog)) if dialog.tab == id) {
            self.dismiss_sql_ai(cx);
        }
        if matches!(&self.dialog, Some(dialog::Dialog::Write { tab, .. }) if *tab == id) {
            self.dialog = None;
            self.dialog_error = None;
        }
        let tab = self.tabs.remove(index);
        if self.error == Some(TAB_LIMIT) {
            self.error = None;
        }
        self.focus_after_tab_close = true;
        let query = match tab.content {
            Content::Table(table) => Some(table.query),
            Content::Query(query) => Some(*query),
            Content::Diagram(_) => None,
        };
        if let Some(running) = query.and_then(|query| query.running) {
            running.store(true, Ordering::Relaxed);
        }
        if self.active == Some(id) {
            self.active = self
                .tabs
                .get(index.min(self.tabs.len().saturating_sub(1)))
                .map(|tab| tab.id);
        }
        cx.notify();
    }
}
