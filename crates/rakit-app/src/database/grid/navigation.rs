use super::*;

impl DatabaseView {
    pub(super) fn activate(
        &mut self,
        id: u64,
        cell: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        if let Some(grid) = self.grid_mut(id) {
            grid.active = cell;
            cx.notify();
        }
    }

    /// Focus the grid on its first shown cell. False when it has no rows.
    pub(in crate::database) fn enter_grid(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.grid_view(id, cx) else {
            return false;
        };
        let Some(&(row, _)) = view.rows.first() else {
            return false;
        };
        if view.data.columns.is_empty() {
            return false;
        }
        let across = &view.grid.across;
        across.set_offset(point(px(0.), across.offset().y));
        view.grid.scroll.scroll_to_item(0, ScrollStrategy::Nearest);
        view.grid.focus.focus(window, cx);
        TextSelection::clear(window, cx);
        self.activate(id, Some((row, 0)), cx);
        true
    }

    pub(super) fn grid_key(
        &mut self,
        id: u64,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = &event.keystroke;
        let modifiers = keys.modifiers;
        let copy = keys.key.eq_ignore_ascii_case("c")
            && modifiers.platform
            && !modifiers.shift
            && !modifiers.alt
            && !modifiers.control;
        if copy {
            let selected = TextSelection::selected_text(window, cx);
            if !selected.is_empty() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
                cx.stop_propagation();
                return;
            }
        }
        let Some(view) = self.grid_view(id, cx) else {
            return;
        };
        if !view.grid.focus.is_focused(window) {
            return;
        }
        let columns = view.data.columns.len();
        let shown: Vec<usize> = view.rows.iter().map(|row| row.0).collect();
        if shown.is_empty() || columns == 0 {
            return;
        }
        let active = view
            .grid
            .active
            .filter(|(row, column)| shown.contains(row) && *column < columns);
        let Some((row, column)) = active else {
            if keys.key == "down" && !modifiers.modified() {
                self.enter_grid(id, window, cx);
                cx.stop_propagation();
            }
            return;
        };
        if copy {
            self.command(Command::CopyCell(id, row, column), window, cx);
            cx.stop_propagation();
            return;
        }
        if modifiers.platform
            || modifiers.control
            || modifiers.alt
            || (modifiers.shift && keys.key != "tab")
        {
            return;
        }
        let at = shown.iter().position(|&entry| entry == row).unwrap_or(0);
        let last = shown.len() - 1;
        let next = match keys.key.as_str() {
            "space" => {
                if !event.is_held {
                    self.select_row(id, Some(row), cx);
                }
                return cx.stop_propagation();
            }
            "escape" => {
                self.activate(id, None, cx);
                return cx.stop_propagation();
            }
            "enter" | "f2" => {
                self.command(Command::EditCell(id, row, column), window, cx);
                return cx.stop_propagation();
            }
            "up" => Some((at.saturating_sub(1), column)),
            "down" => Some(((at + 1).min(last), column)),
            "left" => Some((at, column.saturating_sub(1))),
            "right" => Some((at, (column + 1).min(columns - 1))),
            "home" => Some((at, 0)),
            "end" => Some((at, columns - 1)),
            "tab" if modifiers.shift => match column.checked_sub(1) {
                Some(column) => Some((at, column)),
                None if at > 0 => Some((at - 1, columns - 1)),
                None => return,
            },
            "tab" if column + 1 < columns => Some((at, column + 1)),
            "tab" if at < last => Some((at + 1, 0)),
            _ => return,
        };
        if let Some((at, column)) = next {
            let grid = view.grid;
            let left = px(CONTROL
                + (0..column)
                    .map(|i| grid.width(&view.data.columns, i))
                    .sum::<f32>());
            let right = left + px(grid.width(&view.data.columns, column));
            let viewport = grid.across.bounds().size.width;
            let position = grid.across.offset();
            let scroll = (-position.x)
                .max(right - viewport)
                .min(left - px(CONTROL))
                .min(grid.across.max_offset().x)
                .max(px(0.));
            grid.across.set_offset(point(-scroll, position.y));
            // Copying takes a text selection first, which is stale by now.
            TextSelection::clear(window, cx);
            if let Some(grid) = self.grid_mut(id) {
                grid.active = Some((shown[at], column));
                grid.scroll.scroll_to_item(at, ScrollStrategy::Nearest);
            }
            cx.notify();
        }
        cx.stop_propagation();
    }
}
