use super::*;

/// The 14 px status column at the end of a row.
fn status_mark(text: &'static str, size: f32) -> Div {
    div()
        .w(px(14.))
        .flex_none()
        .flex()
        .justify_center()
        .text_size(ui_text(size))
        .line_height(ui_text(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// The rows of one folder, growing from or shrinking into its own row and
/// pushing the rows below along.
fn sliding(rows: Vec<AnyElement>, open: bool, turn: usize) -> AnyElement {
    // Every row is as tall as the next, with a pixel of margin above and below.
    let height = px((ROW + 2.) * rows.len() as f32);
    div()
        .flex()
        .flex_col()
        .flex_none()
        .overflow_hidden()
        .children(rows)
        .with_animation(("fold", turn), timing(150), move |folder, delta| {
            folder.h(height * if open { delta } else { 1. - delta })
        })
        .into_any_element()
}

impl Explorer {
    fn entry_row(
        &self,
        entry: Entry,
        depth: usize,
        index: usize,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let selected = self.selected.as_ref().is_some_and(|s| s.path == entry.path);
        let open = self.expanded.contains(&entry.path);
        let mark = self.marks.get(&entry.path).copied();
        let color = match mark {
            Some(Mark::Modified) => theme.warning,
            Some(Mark::Added) => theme.success,
            Some(Mark::Deleted) => theme.error,
            Some(Mark::Ignored) => theme.muted,
            None => theme.secondary,
        };
        let (glyph, tint) = if entry.is_dir {
            (if open { "folder-open" } else { "folder" }, theme.muted)
        } else {
            file_icon(&entry.name, theme)
        };
        let hidden_file = entry.name.starts_with('.');
        let letter = match mark {
            Some(Mark::Modified) => "M",
            Some(Mark::Added) => "A",
            Some(Mark::Deleted) => "D",
            Some(Mark::Ignored) | None => "",
        };
        let chevron = if open {
            "chevron-down"
        } else {
            "chevron-right"
        };
        let (click, menu) = (entry.clone(), entry.clone());
        let click_scope = self.scope.clone();
        let drop_scope = self.scope.clone();
        let menu_scope = self.scope.clone();
        row(("entry", index), selected, theme)
            .relative()
            .children(guides(depth, theme))
            .pl(px(4. + depth as f32 * 14.))
            .when(hidden_file, |row| row.italic())
            .when(
                hidden_file || entry.symlink || mark == Some(Mark::Ignored),
                |row| row.opacity(0.7),
            )
            .text_color(rgb(color))
            .child(
                div()
                    .w(px(10.))
                    .flex_none()
                    .children(entry.is_dir.then(|| icon(chevron, 10., theme.muted))),
            )
            .child(icon(glyph, 14., tint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .when(!letter.is_empty(), |name| {
                                name.font_weight(FontWeight::MEDIUM)
                            })
                            .child(entry.name.clone()),
                    )
                    .children(entry.symlink.then(|| div().flex_none().child("↗"))),
            )
            // A letter or dot keeps the status readable without color.
            .children(mark.filter(|mark| *mark != Mark::Ignored).map(|_| {
                if entry.is_dir {
                    status_mark("•", 16.)
                } else {
                    status_mark(letter, 10.)
                }
            }))
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if click_scope.load(Ordering::Acquire) {
                    return;
                }
                this.focus.focus(window, cx);
                this.select(click.clone(), cx);
                if click.symlink {
                } else if click.is_dir {
                    this.folder = Some(click.path.clone());
                    this.toggle_folder(click.path.clone(), window, cx);
                } else {
                    this.folder = Path::new(&click.path)
                        .parent()
                        .map(|parent| parent.to_string_lossy().into_owned());
                    // One click selects, two open, as in RaKit.
                    if event.click_count() > 1 {
                        this.open_file(click.path.clone(), window, cx);
                    }
                }
            }))
            .when(
                !entry.symlink && (!self.ssh_context || self.remote.is_some()),
                |row| {
                    row.on_drag(
                        DraggedPath {
                            path: entry.path.clone(),
                            remote: self.remote.clone(),
                            scope: self.scope.clone(),
                            name: entry.name.clone(),
                            glyph,
                        },
                        |value, _, _, cx| cx.new(|_| value.clone()),
                    )
                },
            )
            .when(
                self.accepts_drops() && entry.is_dir && !entry.symlink,
                |row| {
                    let folder = entry.path.clone();
                    row.drag_over::<ExternalPaths>(move |row, _, _, _| {
                        row.bg(rgb(theme.accent_soft))
                    })
                    .on_drop(cx.listener(
                        move |this, paths: &ExternalPaths, window, cx| {
                            cx.stop_propagation();
                            if !drop_scope.load(Ordering::Acquire) {
                                this.import(folder.clone(), paths.paths().to_vec(), window, cx);
                            }
                        },
                    ))
                },
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if menu_scope.load(Ordering::Acquire) {
                        return;
                    }
                    this.focus.focus(window, cx);
                    this.select(menu.clone(), cx);
                    this.menu = Some(event.position);
                }),
            )
            .into_any_element()
    }

    pub(super) fn visible_entries(&self, folder: &str) -> Vec<&Entry> {
        let Some(directory) = self.listings.get(folder) else {
            return Vec::new();
        };
        let mut entries: Vec<&Entry> = directory
            .entries
            .iter()
            .filter(|entry| self.hidden || !entry.name.starts_with('.'))
            .collect();
        entries.sort_by_key(|entry| !entry.is_dir);
        entries
    }

    /// The expanded tree under `folder`, depth first.
    fn tree(
        &self,
        folder: &str,
        depth: usize,
        rows: &mut Vec<AnyElement>,
        theme: Theme,
        cx: &mut Context<Self>,
    ) {
        for entry in self.visible_entries(folder) {
            let index = rows.len();
            rows.push(self.entry_row(entry.clone(), depth, index, theme, cx));
            if !entry.is_dir {
                continue;
            }
            match self.fold.as_ref().filter(|fold| fold.path == entry.path) {
                // A folder sliding shut keeps its rows until it is gone.
                Some(fold) => {
                    let mut inside = Vec::new();
                    self.tree(&entry.path, depth + 1, &mut inside, theme, cx);
                    rows.push(sliding(inside, fold.open, fold.turn));
                }
                None if self.expanded.contains(&entry.path) => {
                    self.tree(&entry.path, depth + 1, rows, theme, cx);
                }
                None => {}
            }
        }
    }

    pub(super) fn files(&self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        let Some(Entry {
            name, path: root, ..
        }) = self.root_entry()
        else {
            return rows;
        };
        let mark = self.marks.get(&root).copied();
        let color = match mark {
            Some(Mark::Modified) => theme.warning,
            Some(Mark::Added) => theme.success,
            Some(Mark::Deleted) => theme.error,
            _ => theme.secondary,
        };
        let changed = mark.is_some_and(|mark| mark != Mark::Ignored);
        let click_scope = self.scope.clone();
        let menu_scope = self.scope.clone();
        rows.push(
            row(
                "tree-root",
                self.selected.as_ref().is_some_and(|e| e.path == root),
                theme,
            )
            .pl(px(8.))
            .text_color(rgb(color))
            .child(
                div()
                    .w(px(10.))
                    .child(icon("chevron-down", 10., theme.muted)),
            )
            .child(icon("folder", 14., theme.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .when(changed, |name| name.font_weight(FontWeight::MEDIUM))
                    .child(name),
            )
            .children(changed.then(|| status_mark("•", 16.)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if click_scope.load(Ordering::Acquire) {
                    return;
                }
                this.focus.focus(window, cx);
                this.folder = this.root.clone();
                if let Some(entry) = this.root_entry() {
                    this.select(entry, cx);
                }
                this.reload_keeping(window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if menu_scope.load(Ordering::Acquire) {
                        return;
                    }
                    this.focus.focus(window, cx);
                    if let Some(entry) = this.root_entry() {
                        this.select(entry, cx);
                        this.menu = Some(event.position);
                    }
                }),
            )
            .into_any_element(),
        );
        self.tree(&root, 1, &mut rows, theme, cx);
        rows
    }

    pub(super) fn root_entry(&self) -> Option<Entry> {
        let path = self.root.clone()?;
        Some(Entry {
            name: Path::new(&path)
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned()),
            path,
            is_dir: true,
            symlink: false,
        })
    }
}
