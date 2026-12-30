use super::*;

impl Grid {
    fn page_size_picker(&self, busy: bool, cx: &mut App) -> Entity<Dropdown> {
        let picker = &self.page_sizes;
        let current = picker.read(cx);
        let selected = PAGE_SIZES.iter().position(|&size| size == self.size);
        let custom = selected.is_none();
        if current.disabled != busy
            || current.items.len() != PAGE_SIZES.len() + usize::from(custom)
            || current
                .items
                .get(current.selected)
                .and_then(|item| item.parse().ok())
                != Some(self.size)
        {
            picker.update(cx, |picker, cx| {
                picker.disabled = busy;
                picker.items.truncate(PAGE_SIZES.len());
                // An explicit SQL LIMIT can differ from every preset.
                if custom {
                    picker.items.push(self.size.to_string().into());
                }
                picker.selected = selected.unwrap_or(PAGE_SIZES.len());
                cx.notify();
            });
        }
        picker.clone()
    }
}

impl DatabaseView {
    pub(in crate::database) fn result_status(
        &self,
        id: u64,
        view: &View<'_>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> Div {
        let count = view.rows.len();
        let offset = view.offset as usize;
        let range = if !view.needle.is_empty() {
            tf(
                "{0} matching rows on this page",
                &[&format_count(count as u64)],
            )
        } else if (offset > 0 || view.has_next) && count > 0 {
            tf(
                "Rows {0}–{1}",
                &[
                    &format_count((offset + 1) as u64),
                    &format_count((offset + count) as u64),
                ],
            )
        } else {
            tf("Rows shown: {0}", &[&format_count(count as u64)])
        };
        let elapsed = view.data.elapsed_ms;
        let tone = match elapsed {
            0..100 => theme.success,
            100..=1000 => theme.warning,
            _ => theme.error,
        };
        let mut status = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .min_h(px(32.))
            .px(px(12.))
            .border_t_1()
            .border_color(rgb(theme.line))
            .text_size(ui_text(11.))
            .text_color(rgb(theme.muted))
            .child(badge(range, None, theme))
            .children(
                view.total
                    .map(|total| badge(tf("Total {0}", &[&format_count(total)]), None, theme)),
            )
            .child(badge(
                format!("{} ms", format_count(elapsed)),
                Some(tone),
                theme,
            ));
        if view.data.truncated {
            status = status.child(badge(
                t("Result truncated").to_owned(),
                Some(theme.warning),
                theme,
            ));
        }
        if view.data.more_columns {
            status = status.child(badge(
                t("Showing the first 128 columns").to_owned(),
                Some(theme.warning),
                theme,
            ));
        }
        let size = view.grid.size;
        let embedded = self
            .tabs
            .iter()
            .any(|tab| tab.id == id && matches!(tab.content, Content::Table(_)));
        let busy = self.grid_busy(id);
        let mut actions = div()
            .ml_auto()
            .flex()
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(px(6.));
        if !embedded || view.page.is_some() {
            actions = actions.child(
                div()
                    .debug_selector(|| "database-page-size-group".into())
                    .flex_none()
                    .child(view.grid.page_size_picker(busy, cx)),
            );
        }
        let pages = view.page_count();
        if pages > 1 || offset > 0 || view.has_next || (view.page.is_some() && pages == 1) {
            let current = view.page_number();
            let go =
                |name: &'static str, glyph: &'static str, label: &'static str, to: Option<u32>| {
                    icon_button(name, glyph, t(label), theme)
                        .size(px(23.))
                        .map(|button| match to {
                            Some(to) => button.on_click(cx.listener(move |this, _, _, cx| {
                                this.browse(id, cx, |grid| grid.offset = to)
                            })),
                            None => button.opacity(0.35),
                        })
                };
            let previous = go(
                "database-previous",
                "chevron-left",
                "Previous page",
                (!busy && view.offset > 0).then(|| view.offset.saturating_sub(size)),
            );
            let next = go(
                "database-next",
                "chevron-right",
                "Next page",
                (!busy && view.has_next).then(|| view.offset.saturating_add(size)),
            );
            let mut paging = div()
                .debug_selector(|| "database-page-navigation".into())
                .flex()
                .items_center()
                .gap(px(2.))
                .child(previous);
            if pages > 0 {
                let numbers = page_numbers(current, pages);
                for (index, &target) in numbers.iter().enumerate() {
                    if index > 0 && target > numbers[index - 1] + 1 {
                        paging = paging.child("…");
                    }
                    paging = paging.child(
                        crate::ui::page_number(
                            ("database-page", target as usize),
                            format_count(target),
                            target == current,
                            theme,
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !busy && target != current {
                                this.browse(id, cx, |grid| grid.offset = (target - 1) * size)
                            }
                        })),
                    );
                }
            } else {
                paging = paging.child(tf("Page {0}", &[&format_count(current)]));
            }
            actions = actions.child(paging.child(next));
        }
        status.child(actions)
    }
}

/// All pages up to seven; otherwise the ends and three around the current one.
fn page_numbers(current: u32, count: u32) -> Vec<u32> {
    if count <= 7 {
        return (1..=count).collect();
    }
    let middle = current.min(count - 1).max(2);
    let mut numbers = vec![1, middle - 1, middle, middle + 1, count];
    numbers.dedup();
    numbers
}

#[cfg(test)]
mod tests {
    use super::{DatabaseView, Grid, PAGE_SIZES, page_numbers};
    use crate::prefs::Prefs;

    #[gpui::test]
    fn page_size_tracks_custom_limits_and_returns_to_presets(cx: &mut gpui::TestAppContext) {
        let root = tempfile::tempdir().unwrap();
        let data =
            rakit_core::DataDir::new(root.path(), Some(&root.path().join("profile"))).unwrap();
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
        });
        let (view, cx) = cx.add_window_view(|_, cx| DatabaseView::new(&data, cx));
        view.update_in(cx, |_, window, cx| {
            let mut grid = Grid::new(window, cx);
            for (size, busy) in [(12, false), (7, true), (25, false)] {
                grid.size = size;
                let picker = grid.page_size_picker(busy, cx);
                let picker = picker.read(cx);
                assert_eq!(picker.items[picker.selected].as_ref(), size.to_string());
                assert_eq!(picker.disabled, busy);
                assert_eq!(
                    picker.items.len(),
                    PAGE_SIZES.len() + usize::from(size != 25)
                );
            }
        });
    }

    #[test]
    fn page_numbers_keep_the_ends() {
        assert_eq!(page_numbers(1, 3), [1, 2, 3]);
        assert_eq!(page_numbers(1, 20), [1, 2, 3, 20]);
        assert_eq!(page_numbers(10, 20), [1, 9, 10, 11, 20]);
        assert_eq!(page_numbers(20, 20), [1, 18, 19, 20]);
    }
}
