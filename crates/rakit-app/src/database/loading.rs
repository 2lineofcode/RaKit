use super::*;

enum TableData {
    Page(sqlite::Page),
    Structure(sqlite::Structure),
}

impl DatabaseView {
    pub(super) fn reload(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return;
        };
        let profile = tab.profile;
        let diagram = match &tab.content {
            Content::Diagram(diagram) => Some(diagram.clone()),
            Content::Table(table) if table.show_diagram => table.diagram.clone(),
            _ => None,
        };
        if let Some(diagram) = diagram {
            if let Some(source) = self.diagram_source(profile) {
                diagram.update(cx, |diagram, cx| diagram.load(source, cx));
            }
            return;
        }
        let properties = matches!(&tab.content, Content::Table(table) if table.properties);
        if !properties && self.reload_projected(id, cx) {
            return;
        }
        if let Some(target) = self
            .profiles
            .iter()
            .find(|entry| entry.id == profile)
            .and_then(|entry| entry.postgres.clone())
        {
            if let Some(password) = self.postgres_passwords.get(&profile).cloned() {
                self.reload_postgres(id, target, password, cx);
            }
            return;
        }
        let Some(path) = self.path(profile) else {
            return;
        };
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        tab.generation += 1;
        let generation = tab.generation;
        let name = table.name.clone();
        let properties = table.properties;
        let rakit_core::database::PageRequest {
            offset,
            size,
            sort,
            filters,
        } = table.grid.page_request();
        tab.error = None;
        tab.load = Some(cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_spawn(async move {
                    if properties {
                        sqlite::structure(&path, &name).map(TableData::Structure)
                    } else {
                        sqlite::preview(&path, &name, offset, size, sort.as_ref(), &filters)
                            .map(TableData::Page)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                view.finish_load(id, generation, offset, properties, loaded, cx)
            });
        }));
        cx.notify();
    }

    fn reload_postgres(
        &mut self,
        id: u64,
        target: postgres::Target,
        password: Arc<Zeroizing<Vec<u8>>>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab(id) else {
            return;
        };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        let Some(relation) = table.postgres_relation.clone() else {
            return;
        };
        let Some(runtime) = crate::runtime::get() else {
            tab.error = Some("Unable to start the PostgreSQL worker.");
            cx.notify();
            return;
        };
        let properties = table.properties;
        let rakit_core::database::PageRequest {
            offset,
            size,
            sort,
            filters,
        } = table.grid.page_request();
        tab.error = None;
        let mut job = PostgresJob(runtime.spawn(async move {
            if properties {
                postgres::structure(&target, &password, &relation)
                    .await
                    .map(TableData::Structure)
            } else {
                postgres::preview(
                    &target,
                    &password,
                    &relation,
                    offset,
                    size,
                    sort.as_ref(),
                    &filters,
                )
                .await
                .map(TableData::Page)
            }
        }));
        tab.generation += 1;
        let generation = tab.generation;
        tab.load = Some(cx.spawn(async move |view, cx| {
            let loaded = (&mut job.0)
                .await
                .unwrap_or(Err("Unable to read PostgreSQL table data."));
            let _ = view.update(cx, |view, cx| {
                view.finish_load(id, generation, offset, properties, loaded, cx)
            });
        }));
        cx.notify();
    }

    fn finish_load(
        &mut self,
        id: u64,
        generation: u64,
        offset: u32,
        properties: bool,
        loaded: Result<TableData, &'static str>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tab(id).filter(|tab| tab.generation == generation) else {
            return;
        };
        let Content::Table(table) = &mut tab.content else {
            return;
        };
        tab.load = None;
        tab.error = loaded.as_ref().err().copied();
        match loaded {
            Ok(TableData::Page(page)) => {
                // Indices from the previous page are invalid even while the first page reloads.
                table.grid.reset_rows();
                if offset > 0 && page.rows.rows.is_empty() {
                    table.grid.offset = 0;
                    self.reload(id, cx);
                    return;
                }
                table.page = Some(page);
                table.page_offset = offset;
            }
            Ok(TableData::Structure(structure)) => table.structure = Some(structure),
            Err(_) if properties => table.structure = None,
            // Keep the last page and its toolbar available for retry.
            Err(_) => {}
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Content, DatabaseView, Prefs, TableData, sqlite};
    use gpui::TestAppContext;
    use rakit_core::{DataDir, database, settings::Settings};

    #[gpui::test]
    fn empty_page_clears_selection_before_retry_and_ignores_stale_results(cx: &mut TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data = DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        let path = root.path().join("items.db");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch(
            "CREATE TABLE items(id INTEGER PRIMARY KEY); INSERT INTO items VALUES (1);",
        )
        .unwrap();
        let profile = database::save_sqlite(&data, None, &path, Some("Items")).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Settings::default()));
        });
        let (view, cx) = cx.add_window_view(|_, cx| DatabaseView::new(&data, cx));
        cx.executor().allow_parking();
        cx.run_until_parked();
        view.update_in(cx, |view, window, cx| {
            view.open_table(profile, "items".into(), window, cx)
        });
        cx.run_until_parked();

        // Deliver the empty page synchronously to inspect the grid before the retry completes.
        let empty = sqlite::preview(&path, "items", 100, 100, None, &[]).unwrap();
        view.update(cx, |view, cx| {
            let id = view.active.unwrap();
            let tab = view.tab(id).unwrap();
            let generation = tab.generation;
            let Content::Table(table) = &mut tab.content else {
                panic!()
            };
            assert_eq!(table.page.as_ref().unwrap().rows.rows.len(), 1);
            table.grid.selected.insert(0);
            table.grid.active = Some((0, 0));
            table.grid.offset = 100;
            view.finish_load(id, generation, 100, false, Ok(TableData::Page(empty)), cx);
            view.finish_load(id, generation, 100, false, Err("stale reply"), cx);
            let tab = view.tab(id).unwrap();
            assert!(tab.load.is_some() && tab.error.is_none());
            let Content::Table(table) = &tab.content else {
                panic!()
            };
            assert_eq!(table.grid.offset, 0);
            assert!(table.grid.selected.is_empty());
            assert_eq!(table.grid.active, None);
        });
        cx.run_until_parked();
        view.update(cx, |view, cx| {
            let id = view.active.unwrap();
            let tab = view.tab(id).unwrap();
            assert!(tab.load.is_none() && tab.error.is_none());
            let Content::Table(table) = &tab.content else {
                panic!()
            };
            assert_eq!(table.page_offset, 0);
            assert_eq!(table.page.as_ref().unwrap().rows.rows.len(), 1);
            view.change_table(id, cx, |table| table.grid.offset = 100);
        });
        cx.run_until_parked();
        view.read_with(cx, |view, _| {
            let tab = &view.tabs[0];
            let Content::Table(table) = &tab.content else {
                panic!()
            };
            assert_eq!(table.grid.offset, 0);
            assert_eq!(table.page_offset, 0);
            assert!(tab.load.is_none() && tab.error.is_none());
        });
    }
}
