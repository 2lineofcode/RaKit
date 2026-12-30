use super::*;

impl NotesView {
    pub(in crate::notes) fn editor_menu(
        &mut self,
        position: Point<Pixels>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.writable {
            self.explorer.menu = Some((position, Menu::Editor));
            cx.notify();
        }
    }

    pub(in crate::notes) fn show_context_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((position, menu)) = self.explorer.menu.take() else {
            return;
        };
        #[cfg(target_os = "macos")]
        let Some(native_view) = crate::notes::native_menu::view(window) else {
            return;
        };
        let mut actions = Vec::new();
        let items = self.menu_entries(&menu, &mut actions);
        let selected = self.selected;
        let version = self.version;
        let editing = matches!(menu, Menu::Editor);
        cx.spawn_in(window, async move |view, cx| {
            #[cfg(target_os = "macos")]
            let selected_item = crate::notes::native_menu::popup(&native_view, position, &items);
            #[cfg(target_os = "linux")]
            let selected_item = crate::notes::native_menu::popup(cx, position, &items).await;
            if let Some(index) = selected_item {
                let _ = view.update_in(cx, |view, window, cx| {
                    if view.visible
                        && !view.busy()
                        && view.dialog.is_none()
                        && (!editing || (view.selected == selected && view.version == version))
                    {
                        actions[index](view, window, cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }

    fn menu_entries(
        &self,
        menu: &Menu,
        actions: &mut Vec<Run>,
    ) -> Vec<crate::notes::native_menu::Item> {
        use crate::notes::native_menu::Item;
        let mut entries = Vec::new();
        let line = || (SharedString::default(), false, Choice::Separator);
        let submenu = |menu| Choice::Submenu(menu);
        let command = |action: Action| {
            Choice::Run(Box::new(move |view, _, cx| {
                view.editor
                    .update(cx, |editor, cx| editor.command(action, cx));
            }))
        };
        let run = |action: fn(&mut NotesView, &mut Window, &mut Context<NotesView>)| {
            Choice::Run(Box::new(action))
        };
        match menu {
            Menu::Items(items, parent) => {
                let parent = *parent;
                let writable = self.writable && !self.busy();
                entries.push((
                    t("New note").into(),
                    writable && self.notes.len() < 200,
                    Choice::Run(Box::new(move |view, window, cx| {
                        view.create(parent, window, cx);
                    })),
                ));
                entries.push((
                    t("New folder").into(),
                    writable && self.folders.len() < 100,
                    Choice::Run(Box::new(move |view, window, cx| {
                        view.name_dialog(None, parent, window, cx);
                    })),
                ));
                if !items.is_empty() {
                    entries.push(line());
                    let single = (items.len() == 1).then(|| items[0]);
                    entries.push((
                        t("Rename").into(),
                        writable && single.is_some(),
                        Choice::Run(Box::new(move |view, window, cx| {
                            view.name_dialog(single, None, window, cx);
                        })),
                    ));
                    let moving = items.clone();
                    entries.push((
                        t("Move to…").into(),
                        writable,
                        submenu(Menu::MoveTo(moving)),
                    ));
                    let removing = items.clone();
                    entries.push((
                        t("Delete selected items").into(),
                        writable,
                        Choice::Run(Box::new(move |view, _, cx| {
                            view.error = None;
                            view.dialog = Some(Dialog::Delete(removing.clone()));
                            cx.notify();
                        })),
                    ));
                }
            }
            Menu::MoveTo(items) => {
                let targets = std::iter::once((None, t("Notes root").to_owned())).chain(
                    self.folders.iter().map(|folder| {
                        (
                            Some(folder.id),
                            folder_path(Some(folder.id), &self.folders).join(" / "),
                        )
                    }),
                );
                for (target, label) in targets {
                    let moving = items.clone();
                    entries.push((
                        label.into(),
                        can_move(items, target, &self.folders),
                        Choice::Run(Box::new(move |view, window, cx| {
                            view.move_items(moving.clone(), target, window, cx);
                        })),
                    ));
                }
            }
            Menu::Editor => {
                entries.push((t("Add external link").into(), true, command(Action::Link)));
                entries.push(line());
                entries.push((t("Format").into(), true, submenu(Menu::Format)));
                entries.push((t("Paragraph").into(), true, submenu(Menu::Paragraph)));
                entries.push((t("Insert").into(), true, submenu(Menu::Insert)));
                entries.push(line());
                entries.push((
                    t("Cut").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.cut(cx))),
                ));
                entries.push((
                    t("Copy").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.copy(cx))),
                ));
                entries.push((
                    t("Paste").into(),
                    true,
                    run(|view, _, cx| {
                        view.editor
                            .update(cx, |editor, cx| editor.paste_clipboard(cx))
                    }),
                ));
                entries.push((
                    t("Select all").into(),
                    true,
                    run(|view, _, cx| view.editor.update(cx, |editor, cx| editor.select_all(cx))),
                ));
            }
            Menu::Format => {
                for (label, action) in [
                    (t("Bold"), Action::Bold),
                    (t("Italic"), Action::Italic),
                    (t("Strikethrough"), Action::Strike),
                    (t("Inline code"), Action::Code),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
            Menu::Paragraph => {
                for (label, action) in [
                    (t("Normal text"), Action::Paragraph),
                    (t("Heading 1"), Action::H1),
                    (t("Heading 2"), Action::H2),
                    (t("Heading 3"), Action::H3),
                    (t("Bulleted list"), Action::Bullet),
                    (t("Numbered list"), Action::Numbered),
                    (t("Task list"), Action::Task),
                    (t("Quote"), Action::Quote),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
            Menu::Insert => {
                for (label, action) in [
                    (t("Table"), Action::Table),
                    (t("Horizontal rule"), Action::Rule),
                    (t("Code block"), Action::CodeBlock),
                ] {
                    entries.push((label.into(), true, command(action)));
                }
            }
        }
        entries
            .into_iter()
            .map(|(label, enabled, choice)| match choice {
                Choice::Separator => Item::Separator,
                Choice::Submenu(menu) => {
                    Item::Submenu(label, enabled, self.menu_entries(&menu, actions))
                }
                Choice::Run(run) => {
                    let index = actions.len();
                    actions.push(run);
                    Item::Action(label, enabled, index)
                }
            })
            .collect()
    }
}

type Run = Box<dyn Fn(&mut NotesView, &mut Window, &mut Context<NotesView>)>;

enum Choice {
    Separator,
    Submenu(Menu),
    Run(Run),
}
