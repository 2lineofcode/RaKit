use super::*;

impl DatabaseView {
    pub(super) fn command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::Open(id) => self.request_catalog(id, window, cx),
            Command::Close(id) => {
                if self.can_close_connection(id) {
                    self.close_connection(id, cx);
                }
            }
            Command::Files(command) => self.file_command(command, window, cx),
            Command::Query(id) => self.open_query(id, String::new(), window, cx),
            Command::Rename(id) => self.start_rename(id, window, cx),
            Command::EditConnection(id) => self.edit_postgres_connection(id, window, cx),
            Command::Locate(id) => self.choose_file(Some(id), cx),
            Command::Remove(id) => self.confirm_remove(id, window, cx),
            Command::Data(profile, name) => self.open_relation(profile, name, false, window, cx),
            Command::Structure(profile, name) => {
                self.open_relation(profile, name, true, window, cx)
            }
            Command::EditTable(profile, name) => {
                if self.can_edit_schema(profile, &name) {
                    self.open_relation(profile, name.clone(), true, window, cx);
                    if self.relation_at(self.active) == Some((profile, name.as_str()))
                        && let Some(id) = self.active
                    {
                        self.edit_schema(id, schema::Area::Table, window, cx);
                    }
                }
            }
            Command::Diagram(profile, name) => self.open_diagram(profile, name, window, cx),
            Command::Select(profile, name) => {
                let sql = query::table_statement(self.server_engine(profile), &name, 100, 0);
                let length = sql.len();
                let previous = self.next_id;
                self.open_query(profile, sql, window, cx);
                if self.next_id != previous
                    && let Some(query) = self.active.and_then(|id| self.query(id))
                {
                    query
                        .editor
                        .update(cx, |editor, cx| editor.set_selected_range(0..length, cx));
                }
            }
            Command::CollapseAll => self.collapse_all(window, cx),
            Command::CloseAll => {
                if self.busy || self.query_in_progress() {
                    return;
                }
                let open: Vec<_> = self.catalogs.keys().copied().collect();
                for id in open {
                    self.close_connection(id, cx);
                }
            }
            Command::CloseOthers(keep) => self.request_close_tabs(Some(keep), cx),
            Command::CloseTabs => self.request_close_tabs(None, cx),
            Command::Target(id, profile) => {
                self.switch_query_connection(id, profile, window, cx);
            }
            Command::Reload(id) if self.query(id).is_some_and(|query| query.rows.is_some()) => {
                self.rerun(id, window, cx)
            }
            Command::Reload(id) => {
                if let Some(grid) = self.grid_mut(id) {
                    grid.reset_rows();
                }
                self.reload(id, cx);
            }
            Command::PageSize(id, size) => self.browse(id, cx, |grid| {
                grid.size = size;
                grid.offset = 0;
            }),
            Command::CopyResults(id) => self.open_results(id, true, window, cx),
            Command::ExportResults(id) => self.open_results(id, false, window, cx),
            Command::AddRow(id) => self.open_form(id, edit::RowAction::Add, None, window, cx),
            Command::EditRow(id, row) => {
                self.open_form(id, edit::RowAction::Edit, Some(row), window, cx)
            }
            Command::DuplicateRow(id, row) => {
                self.open_form(id, edit::RowAction::Duplicate, Some(row), window, cx)
            }
            Command::DeleteRows(id, rows) => self.open_delete(id, &rows, window, cx),
            Command::CopyCell(id, row, _) | Command::CopyRow(id, row) => {
                let Some(view) = self.grid_view(id, cx) else {
                    return;
                };
                let column = match command {
                    Command::CopyCell(_, _, column) => Some(column),
                    _ => None,
                };
                if !view.data.complete(row, column) {
                    self.fail(id, edit::INCOMPLETE, cx);
                    return;
                }
                let Some(values) = view.data.rows.get(row) else {
                    return;
                };
                let text = match column {
                    Some(index) => {
                        let Some(value) = values.get(index) else {
                            return;
                        };
                        value.clone().unwrap_or_else(|| "NULL".into())
                    }
                    None => export::tsv_row(values),
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            Command::EditCell(id, row, column) => self.open_cell(id, row, column, window, cx),
            Command::Operator(chosen) => {
                if let Some(dialog::Dialog::Filter { operator, .. }) = &mut self.dialog {
                    *operator = chosen;
                }
            }
        }
        cx.notify();
    }

    pub(super) fn open_relation(
        &mut self,
        profile: i64,
        name: String,
        properties: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let relation = name.clone();
        self.open_table(profile, name, window, cx);
        let shown = self.active.and_then(|id| {
            let tab = self.tabs.iter().find(|tab| tab.id == id)?;
            match &tab.content {
                Content::Table(table) if tab.profile == profile && table.name == relation => {
                    Some((id, table.properties, table.show_diagram))
                }
                _ => None,
            }
        });
        if let Some((id, shown, er)) = shown
            && (shown != properties || er)
        {
            self.change_table(id, cx, |table| {
                table.properties = properties;
                table.show_diagram = false;
            });
        }
    }

    pub(super) fn relation_at(&self, id: Option<u64>) -> Option<(i64, &str)> {
        let tab = self.tabs.iter().find(|tab| Some(tab.id) == id)?;
        match &tab.content {
            Content::Table(table) => Some((tab.profile, &table.name)),
            _ => None,
        }
    }
}
