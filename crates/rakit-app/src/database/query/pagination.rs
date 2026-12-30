use super::*;

/// The statement RaKit writes above a table's rows.
fn table_select(name: &str, size: u32, offset: u32) -> String {
    let name = format!(r#""main"."{}""#, name.replace('"', r#""""#));
    qualified_select(&name, size, offset)
}

fn qualified_select(name: &str, size: u32, offset: u32) -> String {
    let offset = if offset == 0 {
        String::new()
    } else {
        format!(" OFFSET {offset}")
    };
    format!("SELECT * FROM {name} LIMIT {size}{offset};")
}

pub(in crate::database) fn table_statement(
    engine: Option<postgres::Engine>,
    name: &str,
    size: u32,
    offset: u32,
) -> String {
    match engine {
        Some(_) => qualified_select(name, size, offset),
        None => table_select(name, size, offset),
    }
}

pub(super) fn page_from_select(prefix: &str, text: &str) -> Option<(u32, u32)> {
    let rest = text.trim_end().strip_prefix(prefix.strip_suffix("0;")?)?;
    let rest = rest.strip_suffix(';').unwrap_or(rest);
    let mut words = rest.split_ascii_whitespace();
    let size = words.next()?;
    let size = result::PAGE_SIZES
        .into_iter()
        .find(|option| option.to_string() == size)?;
    let offset = match words.next() {
        Some(keyword) if keyword.eq_ignore_ascii_case("OFFSET") => {
            let value = words.next()?;
            if !value.bytes().all(|digit| digit.is_ascii_digit()) {
                return None;
            }
            value.parse().ok()?
        }
        None => 0,
        _ => return None,
    };
    words.next().is_none().then_some((size, offset))
}

impl DatabaseView {
    /// Keep the table's `SELECT` in step with the pager, unless it was edited.
    pub(in crate::database) fn sync_sql(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let active = self.active;
        let engine = active.and_then(|id| self.query_engine(id));
        let Some(Tab {
            content: Content::Table(table),
            ..
        }) = self.tabs.iter_mut().find(|tab| Some(tab.id) == active)
        else {
            return;
        };
        if let Some(projected) = &table.query.projected {
            let editor = table.query.editor.read(cx);
            let draft = editor.value();
            let statement = if draft.as_ref() == table.query.ran {
                draft.as_ref()
            } else if let Some(engine) = engine {
                postgres::query::statement_at(engine, &draft, editor.cursor())
            } else {
                sql::statement_at(&draft, editor.cursor())
            };
            if statement == table.query.ran
                && let Some(text) =
                    sqlite::projected::page_sql(statement, projected.size, projected.offset)
                && draft.len() - statement.len() + text.len() <= MAX_QUERY_BYTES
            {
                let start = statement.as_ptr() as usize - draft.as_ptr() as usize;
                let start = draft[..start].encode_utf16().count();
                let end = start + statement.encode_utf16().count();
                table.query.ran.clone_from(&text);
                table.query.editor.update(cx, |editor, cx| {
                    editor.replace_text_in_range(Some(start..end), &text, window, cx);
                });
            }
            return;
        }
        let now = (table.grid.size, table.grid.offset);
        if table.query.synced == now {
            return;
        }
        let (size, offset) = table.query.synced;
        table.query.synced = now;
        let prefix = table_statement(engine, &table.name, 0, 0);
        let draft = table.query.editor.read(cx).value();
        if page_from_select(&prefix, &draft) == Some((size, offset)) {
            let text = table_statement(engine, &table.name, now.0, now.1);
            let end = draft.encode_utf16().count();
            table.query.editor.update(cx, |editor, cx| {
                editor.replace_text_in_range(Some(0..end), &text, window, cx);
            });
        }
    }

    /// Reuse the successful SELECT, its verified target, and current grid
    /// controls for reloads and page changes.
    pub(in crate::database) fn reload_projected(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(query) = self.query(id).filter(|query| query.projected.is_some()) else {
            return false;
        };
        if query.running.is_some() || query.file.as_ref().is_some_and(|file| file.target_pending) {
            return true;
        }
        let Some(tab) = self.tabs.iter().find(|tab| tab.id == id) else {
            return true;
        };
        if query
            .projected
            .as_ref()
            .is_some_and(|result| result.postgres)
        {
            let statement = query.ran.clone();
            let page = query.grid.page_request();
            let flag = Arc::new(AtomicBool::new(false));
            if let Some(query) = self.query_mut(id) {
                query.running = Some(flag.clone());
            }
            self.execute_postgres(id, statement, false, Some(page), flag, cx);
            return true;
        }
        let Some(path) = self.path(tab.profile) else {
            return true;
        };
        let relation = match &tab.content {
            Content::Table(table) => Some(table.name.clone()),
            _ => None,
        };
        let statement = query.ran.clone();
        let rakit_core::database::PageRequest {
            offset,
            size,
            sort,
            filters,
        } = query.grid.page_request();
        let flag = Arc::new(AtomicBool::new(false));
        if let Some(query) = self.query_mut(id) {
            query.running = Some(flag.clone());
        }
        if let Some(tab) = self.tab(id) {
            tab.error = None;
        }
        cx.spawn(async move |view, cx| {
            let cancel = flag.clone();
            let outcome = cx
                .background_spawn(async move {
                    let read = |offset| {
                        sqlite::projected::read(
                            &path,
                            &statement,
                            relation.as_deref(),
                            Some((size, offset)),
                            sort.as_ref(),
                            &filters,
                            cancel.clone(),
                        )
                    };
                    let page = read(offset)?;
                    if offset > 0
                        && page
                            .as_ref()
                            .is_some_and(|page| page.page.rows.rows.is_empty())
                    {
                        read(0)
                    } else {
                        Ok(page)
                    }
                })
                .await;
            let _ = view.update(cx, |view, cx| {
                let Some(query) = view.query_mut(id) else {
                    return;
                };
                if !query
                    .running
                    .as_ref()
                    .is_some_and(|running| Arc::ptr_eq(running, &flag))
                {
                    return;
                }
                query.running = None;
                match outcome {
                    Ok(Some(page)) => {
                        query.grid.offset = page.offset;
                        query.grid.reset_rows();
                        query.projected = Some(page);
                    }
                    Ok(None) => {
                        query.clear_result();
                        view.fail(id, "Unable to read table data.", cx);
                    }
                    Err(error) => view.fail(id, error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
        true
    }
}
