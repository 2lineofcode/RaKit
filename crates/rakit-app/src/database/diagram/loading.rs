use super::*;

impl DatabaseView {
    pub(in crate::database) fn diagram_source(&self, profile: i64) -> Option<Source> {
        if let Some(path) = self.path(profile) {
            return Some(Source::Sqlite(path));
        }
        let target = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)?
            .postgres
            .clone()?;
        if target.engine != postgres::Engine::Postgres {
            return None;
        }
        Some(Source::Postgres(
            target,
            self.postgres_passwords.get(&profile)?.clone(),
        ))
    }

    pub(in crate::database) fn refresh_diagrams(&mut self, profile: i64, cx: &mut Context<Self>) {
        let Some(source) = self.diagram_source(profile) else {
            return;
        };
        for tab in self.tabs.iter().filter(|tab| tab.profile == profile) {
            let (diagram, relation) = match &tab.content {
                Content::Diagram(diagram) => (diagram, None),
                Content::Table(table) => {
                    let Some(diagram) = &table.diagram else {
                        continue;
                    };
                    (diagram, Some(table.name.clone()))
                }
                _ => continue,
            };
            diagram.update(cx, |diagram, cx| {
                diagram.relation = relation;
                diagram.load(source.clone(), cx);
            });
        }
    }

    pub(in crate::database) fn has_table_diagram(&self, profile: i64, relation: &str) -> bool {
        if self.profiles.iter().any(|entry| {
            entry.id == profile
                && entry
                    .postgres
                    .as_ref()
                    .is_some_and(|target| target.engine != postgres::Engine::Postgres)
        }) {
            return false;
        }
        matches!(self.catalogs.get(&profile), Some(crate::database::Catalog::Ready(catalog))
            if catalog.relations.iter().any(|entry| entry.name == relation && !entry.view))
            || matches!(self.catalogs.get(&profile), Some(crate::database::Catalog::Postgres(catalog))
                if catalog.relations.iter().any(|entry| entry.qualified() == relation && !entry.view))
            || self.tabs.iter().any(|tab| {
                tab.profile == profile
                    && matches!(&tab.content, Content::Table(table) if table.name == relation
                    && table.postgres_relation.as_ref().is_some_and(|entry| !entry.view))
            })
    }

    pub(in crate::database) fn open_diagram(
        &mut self,
        profile: i64,
        relation: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.diagram_source(profile);
        if source.is_none() && self.server_engine(profile) != Some(postgres::Engine::Postgres) {
            return;
        }
        if let Some(name) = relation {
            self.open_table(profile, name.clone(), window, cx);
            let Some(id) = self.active else { return };
            let owner = cx.weak_entity();
            let Some(tab) = self.tab(id).filter(|tab| tab.profile == profile) else {
                return;
            };
            let Content::Table(table) = &mut tab.content else {
                return;
            };
            if table.name != name {
                return;
            }
            table.show_diagram = true;
            table.er_focus.focus(window, cx);
            tab.error = None;
            if table.diagram.is_none() {
                let diagram =
                    cx.new(|cx| Diagram::new(owner, profile, Some(name), source, window, cx));
                cx.observe(&diagram, |_, _, cx| cx.notify()).detach();
                if let Some(tab) = self.tab(id)
                    && let Content::Table(table) = &mut tab.content
                {
                    table.diagram = Some(diagram);
                }
            }
            cx.notify();
        } else if let Some(tab) = self
            .tabs
            .iter()
            .find(|tab| tab.profile == profile && matches!(tab.content, Content::Diagram(_)))
        {
            self.active = Some(tab.id);
            self.focus_tab_strip(window, cx);
            cx.notify();
        } else if self.can_open_tab(cx) {
            let owner = cx.weak_entity();
            let view = cx.new(|cx| Diagram::new(owner, profile, None, source, window, cx));
            cx.observe(&view, |_, _, cx| cx.notify()).detach();
            self.push_tab(profile, Content::Diagram(view), cx);
            self.focus_tab_strip(window, cx);
        }
    }
}

impl Diagram {
    pub(in crate::database) fn load(&mut self, source: Source, cx: &mut Context<Self>) {
        self.error = None;
        let relation = self.relation.clone();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let loaded = match source {
                Source::Sqlite(path) => {
                    cx.background_spawn(async move { diagram::read(&path, relation.as_deref()) })
                        .await
                }
                Source::Postgres(target, password) => {
                    if let Some(runtime) = crate::runtime::get() {
                        let mut job = crate::database::PostgresJob(runtime.spawn(async move {
                            postgres::diagram::read(&target, &password, relation.as_deref()).await
                        }));
                        (&mut job.0)
                            .await
                            .unwrap_or(Err("Unable to read table relationships."))
                    } else {
                        Err("Unable to start the PostgreSQL worker.")
                    }
                }
            };
            let _ = this.update(cx, |this, cx| {
                match loaded {
                    Ok(data) => this.data = data,
                    Err(error) => {
                        this.error = Some(error);
                        this.data.tables.clear();
                        this.data.keys.clear();
                        this.data.truncated = false;
                    }
                }
                this.loading = None;
                cx.notify();
            });
        }));
        cx.notify();
    }
}
