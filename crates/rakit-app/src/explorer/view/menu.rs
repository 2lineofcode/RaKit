use super::*;

impl Explorer {
    pub(super) fn context_menu(&self, theme: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let position = self.menu?;
        let entry = self.selected.clone()?;
        let root = self.root.clone()?;
        let is_root = entry.path == root;
        let usable = !entry.symlink && self.remote.as_ref().is_none_or(|remote| remote.idle());
        let relative = entry
            .path
            .strip_prefix(&root)
            .map(|path| path.trim_start_matches('/'))
            .filter(|path| !path.is_empty())
            .unwrap_or(".")
            .to_owned();
        type Run = Box<dyn Fn(&mut Explorer, &mut Window, &mut Context<Explorer>)>;
        let mut items: Vec<(&'static str, bool, bool, Run)> = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push((label, enabled, separated, run));
        };
        item(
            t("New file"),
            usable,
            false,
            Box::new(|this, window, cx| this.start_naming(Naming::New, window, cx)),
        );
        if entry.is_dir {
            let path = entry.path.clone();
            item(
                t("cd to directory"),
                usable,
                true,
                Box::new(move |_, _, cx| cx.emit(Event::Cd(path.clone()))),
            );
            let path = entry.path.clone();
            item(
                t("Open in new tab"),
                usable && (!self.ssh_context || self.ssh_saved),
                false,
                Box::new(move |_, _, cx| cx.emit(Event::NewTab(path.clone()))),
            );
        }
        let path = PathBuf::from(&entry.path);
        item(
            t(if cfg!(target_os = "linux") {
                "Show in file manager"
            } else {
                "Reveal in Finder"
            }),
            usable && !self.ssh_context,
            false,
            Box::new(move |_, _, cx| cx.reveal_path(&path)),
        );
        item(
            t("Rename"),
            usable && !is_root,
            false,
            Box::new(|this, window, cx| this.start_naming(Naming::Rename, window, cx)),
        );
        item(
            "Delete",
            usable && !is_root,
            false,
            Box::new(|this, window, cx| this.delete(window, cx)),
        );
        item(
            t("Insert path"),
            usable,
            true,
            Box::new(|this, _, cx| this.insert_path(cx)),
        );
        let copy = |text: String| -> Run {
            Box::new(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(text.clone())))
        };
        item(t("Copy path"), true, true, copy(entry.path.clone()));
        item(t("Copy relative path"), true, false, copy(relative));
        let rows =
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, enabled, separated, run))| {
                    let scope = self.scope.clone();
                    div()
                        .flex()
                        .flex_col()
                        .when(separated, |group| {
                            group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                        })
                        .child(
                            ui::menu_action(("explorer-menu", index), label, "", enabled, theme)
                                .when(enabled, |row| {
                                    row.on_click(cx.listener(move |this, _, window, cx| {
                                        if scope.load(Ordering::Acquire) {
                                            return;
                                        }
                                        this.menu = None;
                                        run(this, window, cx);
                                        cx.notify();
                                    }))
                                }),
                        )
                })
                .collect::<Vec<_>>();
        let menu = ui::menu(theme)
            .min_w(px(170.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(4.))
                    .child(menu.menu_in("explorer-menu")),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}
