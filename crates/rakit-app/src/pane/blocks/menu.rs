//! Context actions for blocks, paths and the live terminal.

use super::*;
use crate::ui;

use rakit_core::history::storable as runbook_command;

type Run = Box<dyn FnOnce(&mut Pane, &mut Window, &mut Context<Pane>)>;

struct Item {
    label: &'static str,
    enabled: bool,
    separated: bool,
    run: Run,
}

impl Pane {
    /// Copy text of a block and tick its copy button for a moment.
    pub(in crate::pane) fn copy_block(&mut self, id: u64, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.history.copied = Some(id);
        cx.notify();
        cx.spawn(async move |pane, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(1500))
                .await;
            let _ = pane.update(cx, |pane, cx| {
                if pane.history.copied == Some(id) {
                    pane.history.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn open_block_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        path: Option<Found>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.history.picked.contains(&id) {
            self.history.pick(id);
        }
        self.history.selected = Some(id);
        self.history.menu = Some(Menu {
            block: id,
            position,
            path,
            live: None,
            cursor: 0,
            restore: window.focused(cx),
        });
        // The arrows and Escape work the menu.
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The menu of a path clicked in the output.
    pub(in crate::pane) fn open_path_menu(
        &mut self,
        id: u64,
        position: Point<Pixels>,
        path: Found,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_block_menu(id, position, Some(path), window, cx);
    }

    pub(in crate::pane) fn open_live_menu(
        &mut self,
        url: Option<String>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let live = LiveMenu {
            url,
            selection: self.terminal.copy().map(Into::into),
            paste: self.terminal.bracketed_paste(),
        };
        if live.url.is_none() && live.selection.is_none() && !live.paste {
            return false;
        }
        self.history.menu = Some(Menu {
            block: 0,
            position,
            path: None,
            live: Some(live),
            cursor: 0,
            restore: window.focused(cx),
        });
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    fn close_block_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(menu) = self.history.menu.take() {
            if let Some(focus) = menu.restore {
                focus.focus(window, cx);
            }
            cx.notify();
        }
    }

    /// The rows of the open menu: label, enabled, separator above, action.
    fn menu_items(&self, menu: &Menu, cx: &App) -> Vec<Item> {
        let mut items = Vec::new();
        let mut item = |label, enabled, separated, run: Run| {
            items.push(Item {
                label,
                enabled,
                separated,
                run,
            });
        };
        if let Some(live) = &menu.live {
            if let Some(url) = live.url.clone() {
                item(
                    t("Open link in browser"),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.open_url(&url)),
                );
            }
            if let Some(text) = &live.selection {
                let text = text.clone();
                item(
                    t("Copy selection"),
                    true,
                    false,
                    Box::new(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                    }),
                );
            }
            if live.paste {
                item(
                    t("Paste"),
                    true,
                    false,
                    Box::new(|pane, _, cx| pane.paste_clipboard(cx)),
                );
            }
            return items;
        }
        if let Some(Found {
            path,
            folder,
            session,
        }) = menu.path.clone()
        {
            let shown = path.clone();
            // A server path is only good on the connection that has it, and its
            // preview only reads under the current folder.
            let remote = session != 0;
            let target = remote
                .then(|| self.remote_tools())
                .flatten()
                .filter(|_| self.terminal.shell_context().remote_session == session);
            if remote && target.is_none() {
                return items;
            }
            if !folder && let Some(file) = path.to_str().map(str::to_owned) {
                item(
                    t("Preview file"),
                    target.is_none_or(|target| path.starts_with(target.cwd())),
                    false,
                    Box::new(move |_, window, cx| {
                        window.dispatch_action(
                            Box::new(crate::workspace::PreviewPath(file.clone())),
                            cx,
                        )
                    }),
                );
            }
            if folder && let Some(target) = path.to_str().map(str::to_owned) {
                item(
                    t("cd folder"),
                    self.composer_ready(),
                    false,
                    Box::new(move |pane, window, cx| pane.change_directory(&target, window, cx)),
                );
            } else if !remote {
                item(
                    t("Open file"),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.open_with_system(&path)),
                );
            }
            if !remote {
                item(
                    t(if cfg!(target_os = "linux") {
                        "Show in file manager"
                    } else {
                        "Show in Finder"
                    }),
                    true,
                    false,
                    Box::new(move |_, _, cx| cx.reveal_path(&shown)),
                );
            }
            return items;
        }
        let id = menu.block;
        let chosen: Vec<&Arc<Block>> = self
            .history
            .blocks
            .iter()
            .filter(|block| self.history.picked.contains(&block.id) || block.id == id)
            .collect();
        let many = chosen.len() > 1;
        let join = |text: &dyn Fn(&Block) -> String| {
            chosen
                .iter()
                .map(|block| text(block))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if let Some(block) = chosen
            .first()
            .filter(|block| !many && block.exit_status.is_some_and(|exit| exit != 0))
        {
            let block = (*block).clone();
            item(
                t("Explain error"),
                true,
                false,
                Box::new(move |this, window, cx| this.explain_ai(&block, window, cx)),
            );
        }
        let commands = join(&|block| block.command.clone());
        let can_save = !chosen.is_empty()
            && commands.len() <= 65536
            && chosen.iter().all(|block| {
                runbook_command(&block.command)
                    && !block
                        .command
                        .split_whitespace()
                        .any(|word| crate::pane::attach::agent_named(word, None).is_some())
                    && crate::pane::attach::custom_agent(
                        &block.command,
                        &Prefs::get(cx).settings.agent_commands,
                    )
                    .is_none()
            });
        let runbook = can_save.then(|| chosen.iter().map(|block| block.command.clone()).collect());
        let outputs = join(&Block::output);
        let both = join(&|block| format!("{}\n{}", block.command, block.output()));
        let reusable = chosen
            .iter()
            .map(|block| block.command.as_str())
            .filter(|command| !command.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let copy = |text: String| -> Run {
            Box::new(move |this, _, cx| this.copy_block(id, text.clone(), cx))
        };
        let selected = self.selected_text();
        item(
            t("Copy selection"),
            selected.is_some(),
            false,
            copy(selected.unwrap_or_default()),
        );
        item(
            t("Copy command"),
            chosen.iter().all(|block| !block.command.is_empty()),
            false,
            copy(commands),
        );
        item(t("Copy output"), true, false, copy(outputs));
        item(t("Copy command and output"), true, false, copy(both));
        item(
            if self.history.sticky_off {
                t("Show sticky header in pane")
            } else {
                t("Hide sticky header in pane")
            },
            Prefs::get(cx).settings.sticky_headers,
            true,
            Box::new(|this, _, _| this.history.sticky_off = !this.history.sticky_off),
        );
        item(
            t("Jump to command start"),
            true,
            false,
            Box::new(move |this, _, cx| this.history.glide(Some(id), cx.reduce_motion())),
        );
        let saved = chosen
            .first()
            .map(|block| block.command.clone())
            .filter(|command| !many && !command.is_empty());
        item(
            t("Save command"),
            saved.is_some(),
            false,
            Box::new(move |_, window, cx| {
                if let Some(command) = saved.clone() {
                    window
                        .dispatch_action(Box::new(crate::workspace::SaveBlockCommand(command)), cx)
                }
            }),
        );
        item(
            t("Save commands as note…"),
            can_save,
            false,
            Box::new(move |_, window, cx| {
                if let Some(commands) = runbook {
                    window.dispatch_action(Box::new(crate::workspace::SaveRunbook(commands)), cx);
                }
            }),
        );
        let rerun = !many
            && chosen
                .first()
                .is_some_and(|block| self.can_rerun(block, cx));
        item(
            t("Rerun command"),
            rerun && self.broadcast_target().is_some(),
            true,
            Box::new(move |this, window, cx| this.rerun(id, window, cx)),
        );
        item(
            if many {
                t("Reuse selected commands")
            } else {
                t("Reuse command")
            },
            self.composer_ready() && !reusable.is_empty(),
            false,
            Box::new(move |this, window, cx| {
                this.set_draft(&reusable, window, cx);
                this.composer.focus_handle(cx).focus(window, cx);
            }),
        );
        item(
            if self.history.bookmarked(id) {
                t("Remove block bookmark")
            } else {
                t("Bookmark block")
            },
            true,
            false,
            Box::new(move |this, _, _| this.history.toggle_bookmark(id)),
        );
        let filtering = self.history.filter(id).is_some();
        item(
            if filtering {
                t("Hide block filter")
            } else {
                t("Filter block output")
            },
            true,
            true,
            Box::new(move |this, window, cx| this.toggle_filter(id, window, cx)),
        );
        item(
            if many {
                t("Find in selected blocks")
            } else {
                t("Find in block")
            },
            true,
            false,
            Box::new(move |this, window, cx| this.find_in_block(id, window, cx)),
        );
        items
    }

    fn run_menu_item(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.history.menu.clone() else {
            return;
        };
        let mut items = self.menu_items(&menu, cx);
        if items.get(index).is_some_and(|item| item.enabled) {
            let item = items.swap_remove(index);
            self.close_block_menu(window, cx);
            (item.run)(self, window, cx);
            cx.notify();
        }
    }

    /// Keys the output handles before the shell does; true when taken.
    pub(in crate::pane) fn block_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = &event.keystroke;
        let held = key.modifiers;
        let plain = !held.platform && !held.control && !held.alt;
        if let Some(menu) = self.history.menu.clone() {
            let items = self.menu_items(&menu, cx);
            let enabled: Vec<usize> = (0..items.len()).filter(|i| items[*i].enabled).collect();
            let at = enabled.iter().position(|i| *i == menu.cursor).unwrap_or(0);
            match key.key.as_str() {
                "up" | "down" if !enabled.is_empty() => {
                    let step = if key.key == "up" {
                        enabled.len() - 1
                    } else {
                        1
                    };
                    let cursor = enabled[(at + step) % enabled.len()];
                    if let Some(menu) = &mut self.history.menu {
                        menu.cursor = cursor;
                    }
                    cx.notify();
                }
                "enter" | "space" => {
                    if let Some(index) = enabled.get(at) {
                        self.run_menu_item(*index, window, cx);
                    }
                }
                "escape" | "tab" => self.close_block_menu(window, cx),
                _ => {}
            }
            return true;
        }
        if !self.showing_blocks() {
            return false;
        }
        if self.history.picked.is_empty() {
            // Enter on the output goes to the newest output and the composer.
            if key.key == "enter" && !held.modified() {
                self.history.jump_to_bottom();
            }
            return false;
        }
        match key.key.as_str() {
            "up" | "down" if plain => {
                if !self.history.arrow(key.key == "up", held.shift) {
                    self.leave_blocks(window, cx);
                }
            }
            "escape" if plain => self.leave_blocks(window, cx),
            "c" if held.platform && self.selected_text().is_none() => {
                let text = self
                    .history
                    .blocks
                    .iter()
                    .filter(|block| self.history.picked.contains(&block.id))
                    .map(|block| block.output().trim_end_matches('\n').to_owned())
                    .collect::<Vec<_>>()
                    .join("\n");
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
            "enter" if !held.modified() && self.composer_ready() => {
                self.leave_blocks(window, cx);
                self.history.jump_to_bottom();
            }
            // Typing goes to the composer.
            _ if plain && self.composer_ready() => {
                let Some(typed) = key.key_char.clone().filter(|_| key.key != "enter") else {
                    return false;
                };
                if typed.chars().any(char::is_control) {
                    return false;
                }
                self.leave_blocks(window, cx);
                self.history.jump_to_bottom();
                self.compose(&typed, window, cx);
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    fn leave_blocks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history.deselect();
        if self.composer_ready() {
            self.composer.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub(in crate::pane) fn block_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let menu = self.history.menu.clone()?;
        let theme = Prefs::get(cx).theme;
        let items = self.menu_items(&menu, cx);
        let cursor = if items.get(menu.cursor).is_some_and(|item| item.enabled) {
            menu.cursor
        } else {
            items.iter().position(|item| item.enabled).unwrap_or(0)
        };
        let rows = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                div()
                    .flex()
                    .flex_col()
                    .when(item.separated, |group| {
                        group.child(div().h(px(1.)).mx(px(3.)).my(px(4.)).bg(rgb(theme.line)))
                    })
                    .child(
                        ui::menu_item(
                            ("block-menu-item", index),
                            item.label,
                            false,
                            item.enabled && index == cursor,
                            theme,
                        )
                        .when(!item.enabled, |row| row.opacity(0.4).cursor_default())
                        .when(item.enabled, |row| {
                            row.cursor_pointer()
                                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                                    if let Some(menu) = &mut this.history.menu
                                        && menu.cursor != index
                                    {
                                        menu.cursor = index;
                                        cx.notify();
                                    }
                                }))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.run_menu_item(index, window, cx);
                                }))
                        }),
                    )
            })
            .collect::<Vec<_>>();
        let panel = ui::menu(theme)
            .min_w(px(170.))
            .max_h(px(460.))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.history.menu = None;
                cx.notify();
            }))
            .children(rows);
        Some(
            deferred(
                anchored()
                    .position(menu.position)
                    .snap_to_window_with_margin(px(4.))
                    .child(panel.menu_in("block-menu")),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Pane, Prefs, t};
    use rakit_terminal::{Size, Terminal};

    #[gpui::test]
    fn sticky_menu_follows_the_preference_for_both_labels(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            cx.set_global(Prefs::new(Default::default()));
            cx.set_global(crate::history::History::default());
        });
        let size = Size { cols: 80, rows: 24 };
        let (terminal, _, worker) = Terminal::disconnected_ssh(size).unwrap();
        let (pane, cx) = cx.add_window_view(|window, cx| Pane::new(terminal, size, window, cx));
        for enabled in [false, true] {
            cx.update(|_, cx| cx.global_mut::<Prefs>().settings.sticky_headers = enabled);
            pane.update_in(cx, |pane, window, cx| {
                for off in [false, true] {
                    pane.history.sticky_off = off;
                    let label = t(if off {
                        "Show sticky header in pane"
                    } else {
                        "Hide sticky header in pane"
                    });
                    pane.open_block_menu(1, Default::default(), None, window, cx);
                    let items = pane.menu_items(pane.history.menu.as_ref().unwrap(), cx);
                    let index = items.iter().position(|item| item.label == label).unwrap();
                    assert_eq!(items[index].enabled, enabled);
                    pane.run_menu_item(index, window, cx);
                    assert_eq!(pane.history.sticky_off, if enabled { !off } else { off });
                }
            });
        }
        worker.stop();
        worker.join();
    }

    #[test]
    fn runbook_omits_private_commands_and_credential_arguments() {
        assert!(super::runbook_command("make test"));
        for command in [
            " hidden",
            "API_KEY=example curl host",
            "psql postgres://user:test@db",
            "tool --password example",
            "curl -H 'Authorization: Bearer test'",
        ] {
            assert!(!super::runbook_command(command));
        }
    }
}
