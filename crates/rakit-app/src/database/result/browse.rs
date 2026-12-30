use super::*;

impl DatabaseView {
    pub(in crate::database) fn grid_busy(&self, id: u64) -> bool {
        self.busy
            || self.tab_running(id)
            || self
                .query(id)
                .and_then(|query| query.file.as_ref())
                .is_some_and(|file| file.target_pending)
            || self
                .query_engine(id)
                .is_none_or(|engine| engine == rakit_core::database::postgres::Engine::Postgres)
                && self.tabs.iter().any(|tab| {
                    tab.id == id && tab.load.is_some() && matches!(tab.content, Content::Table(_))
                })
    }

    pub(in crate::database) fn grid_view(&self, id: u64, cx: &App) -> Option<View<'_>> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        // A source that pages for itself has its offset, total, and next page.
        let (grid, data, page, paged) = match &tab.content {
            Content::Table(table) if !table.query.has_result() => {
                let page = table.page.as_ref()?;
                let paged = (table.page_offset, page.total, page.more);
                (&table.grid, &page.rows, Some(page), Some(paged))
            }
            _ if let Some(query) = self.query(id)
                && let Some(result) = &query.projected =>
            {
                let page = &result.page;
                let paged = (result.offset, page.total, page.more);
                (&query.grid, &page.rows, Some(page), Some(paged))
            }
            _ => {
                let query = self.query(id)?;
                (&query.grid, query.rows.as_ref()?, None, None)
            }
        };
        let needle = grid.search.read(cx).value().trim().to_lowercase();
        let key = ShownKey {
            data: (data.rows.as_ptr() as usize, data.rows.len()),
            needle: needle.clone(),
            sort: grid
                .sort
                .as_ref()
                .map(|sort| (sort.column.clone(), sort.descending)),
            filters: grid
                .filters
                .iter()
                .map(|filter| {
                    (
                        filter.column.clone(),
                        discriminant(&filter.operator),
                        filter.value.clone(),
                    )
                })
                .collect(),
            offset: paged.map_or(grid.offset, |paged| paged.0),
            size: grid.size,
            language: language(),
        };
        let cached = grid
            .shown
            .borrow()
            .as_ref()
            .filter(|shown| shown.key == key)
            .cloned();
        let shown = cached.unwrap_or_else(|| {
            let (order, offset, total, has_next): (Vec<usize>, _, _, _) = match paged {
                Some((offset, total, more)) => {
                    ((0..data.rows.len()).collect(), offset, total, more)
                }
                None => {
                    let order = local_order(data, grid);
                    let total = order.len() as u64;
                    let offset = grid.offset.min(total.saturating_sub(1) as u32);
                    let offset = offset - offset % grid.size;
                    let has_next = u64::from(offset + grid.size) < total;
                    let order = order
                        .into_iter()
                        .skip(offset as usize)
                        .take(grid.size as usize)
                        .collect();
                    (order, offset, Some(total), has_next)
                }
            };
            let rows = order
                .into_iter()
                .enumerate()
                .filter(|(_, index)| {
                    needle.is_empty()
                        || data.rows[*index].iter().any(|value| {
                            value
                                .as_ref()
                                .is_some_and(|value| value.to_lowercase().contains(&needle))
                        })
                })
                .map(|(position, index)| (index, offset as usize + position + 1))
                .collect();
            let shown = Rc::new(Shown {
                key,
                rows: Rc::new(rows),
                offset,
                total,
                has_next,
                preview: OnceCell::new(),
            });
            grid.shown.replace(Some(shown.clone()));
            shown
        });
        Some(View {
            grid,
            data,
            page,
            writable: self.writable && !self.grid_busy(id) && !self.internal_profile(tab.profile),
            column_by_index: self.query(id).is_some_and(|query| {
                query.rows.is_some()
                    || query
                        .projected
                        .as_ref()
                        .is_some_and(|result| result.postgres)
            }),
            rows: shown.rows.clone(),
            offset: shown.offset,
            total: shown.total,
            has_next: shown.has_next,
            needle,
            shown,
        })
    }

    pub(in crate::database) fn grid_mut(&mut self, id: u64) -> Option<&mut Grid> {
        Some(match &mut self.tab(id)?.content {
            Content::Table(table) => {
                if !table.query.has_result() {
                    &mut table.grid
                } else {
                    &mut table.query.grid
                }
            }
            Content::Query(query) => &mut query.grid,
            Content::Diagram(_) => return None,
        })
    }

    /// Change the filters, sort, or page of a grid, reading a table again.
    pub(in crate::database) fn browse(
        &mut self,
        id: u64,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut Grid),
    ) {
        if self.grid_busy(id) {
            return;
        }
        let Some(grid) = self.grid_mut(id) else {
            return;
        };
        change(grid);
        grid.reset_rows();
        grid.scroll.scroll_to_item(0, ScrollStrategy::Top);
        // A query result is already in memory.
        if self.query(id).is_some_and(|query| query.rows.is_none()) {
            self.reload(id, cx);
        }
        cx.notify();
    }

    pub(in crate::database) fn result_source(&self, id: u64) -> Option<&str> {
        let tab = self.tabs.iter().find(|tab| tab.id == id)?;
        if let Some(result) = self.query(id)?.projected.as_ref() {
            return Some(&result.table);
        }
        match &tab.content {
            Content::Table(table) => Some(&table.name),
            _ => None,
        }
    }

    pub(in crate::database) fn editable(&self, view: &View<'_>) -> bool {
        view.writable && view.page.is_some_and(|page| !page.fields.is_empty())
    }

    pub(in crate::database) fn can_add_row(&self, view: &View<'_>) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.add)
            })
    }

    pub(in crate::database) fn can_delete_row(&self, view: &View<'_>, index: usize) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.delete)
                    && page.snapshots.get(index).is_some_and(Option::is_some)
            })
    }

    pub(in crate::database) fn can_duplicate_row(&self, view: &View<'_>, index: usize) -> bool {
        view.writable
            && view.page.is_some_and(|page| {
                page.postgres_writes
                    .as_ref()
                    .map_or(!page.fields.is_empty(), |writes| writes.duplicate)
                    && page.snapshots.get(index).is_some_and(Option::is_some)
            })
    }

    /// Whether the row at `index` can be changed.
    pub(in crate::database) fn row_editable(&self, view: &View<'_>, index: usize) -> bool {
        self.editable(view)
            && view
                .page
                .is_some_and(|page| page.snapshots.get(index).is_some_and(Option::is_some))
    }

    pub(in crate::database) fn toast(
        &self,
        message: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        crate::ui::Toast::success(t(message)).show(window, cx);
    }
}
